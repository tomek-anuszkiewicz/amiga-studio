//! Read and update the browser's committed copy of a packaged disk.

use super::{ClosedTrack, DiskFile, OpenedAdf, WriteStartup};
use crate::host_commands::{StorageFailure, StorageOutcome};
use js_sys::{Array, Reflect, Uint8Array};
use save_state::disk_image::DiskImageFormat;
use std::task::Poll;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{prelude::wasm_bindgen, JsCast, JsValue};

#[derive(Debug)]
struct Reservation(u32);

impl Reservation {
    fn retain(&self) -> Self {
        retain_adf_write(self.0);
        Self(self.0)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        release_adf_write(self.0);
    }
}

#[derive(Debug)]
pub struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
    reservation: Option<Reservation>,
    revision: f64,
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
            revision: self.revision,
            name: self.name.clone(),
        }
    }
}

#[derive(Debug, Default)]
pub struct DiskReads {
    completed: Vec<(DiskFile, bool, Result<OpenedAdf, String>)>,
    requested: Option<(Vec<(DiskFile, bool)>, bool)>,
}

impl DiskReads {
    pub fn prepare(&mut self, files: Vec<(DiskFile, bool)>, allow_contention: bool) -> bool {
        self.requested = Some((files, allow_contention));
        self.poll().unwrap_or(true)
    }

    pub fn poll(&mut self) -> Option<bool> {
        let (files, allow_contention) = self.requested.as_ref()?;
        for (file, writable) in files {
            let writable = *writable;
            if self
                .completed
                .iter()
                .any(|(known, mode, _)| known == file && *mode == writable)
            {
                continue;
            }
            let DiskFile::Browser(id) = file;
            match response(poll_adf_read(*id, writable)) {
                Poll::Pending => return Some(false),
                Poll::Ready(result) => {
                    let result = result.map_err(|error| error.cause).and_then(|result| {
                        let acquired = result.get(1).as_bool() == Some(true);
                        if writable && !acquired && !*allow_contention {
                            return Err("Another mount has reserved this disk for writing".into());
                        }
                        Ok(OpenedAdf {
                            binding: BoundAdf {
                                file: file.clone(),
                                writable: acquired,
                                reservation: acquired.then(|| Reservation(*id)),
                                revision: result.get(2).as_f64().unwrap_or_default(),
                                name: result
                                    .get(3)
                                    .as_string()
                                    .unwrap_or_else(|| "packaged disk".into()),
                            },
                            bytes: Uint8Array::new(&result.get(0)).to_vec(),
                        })
                    });
                    self.completed.push((file.clone(), writable, result));
                }
            }
        }
        Some(true)
    }

    pub fn clear(&mut self) {
        self.requested = None;
        self.completed.clear();
    }

    pub fn open(&self, file: &DiskFile, writable: bool) -> Result<OpenedAdf, String> {
        self.completed
            .iter()
            .find(|(source, mode, _)| source == file && *mode == writable)
            .map(|(_, _, result)| {
                let opened = result.as_ref().map_err(Clone::clone)?;
                let mut binding = opened.binding.authorization_copy();
                // The window owns the lock count. Keep the prepared reservation
                // alive until the candidate mount has retained its own access.
                binding.reservation = opened.binding.reservation.as_ref().map(Reservation::retain);
                binding.writable = binding.reservation.is_some();
                Ok(OpenedAdf {
                    binding,
                    bytes: opened.bytes.clone(),
                })
            })
            .unwrap_or_else(|| Err("The browser did not prepare this disk".into()))
    }
}

#[wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    fn poll_adf_read(file: u32, writable: bool) -> JsValue;
    fn retain_adf_write(file: u32);
    fn release_adf_write(file: u32);
    fn write_host_track(
        file: u32,
        revision: f64,
        apply: &js_sys::Function,
        valid: &js_sys::Function,
    ) -> js_sys::Promise;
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
    revision: f64,
}

#[derive(Debug)]
pub(super) struct WriteBinding {
    file: u32,
    update: BindingUpdate,
}

impl BoundAdf {
    pub(super) fn write_binding(&self) -> WriteBinding {
        let DiskFile::Browser(file) = self.file;
        WriteBinding {
            file,
            update: BindingUpdate {
                writable: self.writable,
                revision: self.revision,
            },
        }
    }

    pub(crate) fn apply_update(&mut self, update: BindingUpdate) {
        self.revision = update.revision;
        if !update.writable {
            self.release_write();
        }
    }
}

/// The page holds the mount's binding here between batches. While a write is
/// awaiting browser storage the one active task owns the binding.
#[derive(Debug)]
pub(super) struct PageWriter {
    idle: async_channel::Receiver<WriteStartup>,
    park: async_channel::Sender<WriteStartup>,
}

impl PageWriter {
    pub(super) fn schedule(slot: &mut Option<Self>, first: Option<WriteStartup>) {
        if let Some(first) = first {
            let (park, idle) = async_channel::bounded(1);
            *slot = Some(Self {
                park: park.clone(),
                idle,
            });
            Self::run(first, park);
        } else if let Some(writer) = slot {
            if let Ok(idle) = writer.idle.try_recv() {
                Self::run(idle, writer.park.clone());
            }
        }
    }

    fn run(mut startup: WriteStartup, park: async_channel::Sender<WriteStartup>) {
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
        binding.update.revision,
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
            binding.update.revision = -1.0;
        }
    }
    let Poll::Ready(result) = response(value) else {
        return Err(StorageFailure::unpublished(
            "Publish disk recording",
            "Missing browser storage response",
        ));
    };
    result.map(|response| {
        binding.update.revision = response.get(2).as_f64().unwrap_or(binding.update.revision);
        Uint8Array::new(&response.get(0)).to_vec()
    })
}
