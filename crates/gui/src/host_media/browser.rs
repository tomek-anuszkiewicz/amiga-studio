//! Read and update the browser's committed copy of a packaged disk.

use super::{DiskFile, FloppyRecording, OpenedAdf, Poll};
use crate::host_commands::{StorageFailure, StorageOutcome};
use js_sys::{Array, Reflect, Uint8Array};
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
    fn poll_adf_write(
        file: u32,
        revision: f64,
        apply: &mut dyn FnMut(Uint8Array) -> JsValue,
    ) -> JsValue;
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

pub fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, StorageFailure>> {
    let DiskFile::Browser(id) = binding.file;
    let mut apply = |current: Uint8Array| {
        let mut bytes = current.to_vec();
        match recording.apply_to(&mut bytes) {
            Ok(()) => Uint8Array::from(bytes.as_slice()).into(),
            Err(error) => JsValue::from_str(&error),
        }
    };
    let value = poll_adf_write(id, binding.revision, &mut apply);
    if value.is_object() && !Array::is_array(&value) {
        if Reflect::get(&value, &"accessLost".into())
            .ok()
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            binding.release_write();
        }
        if Reflect::get(&value, &"unknown".into())
            .ok()
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            // The next independent recording must start from a fresh revision.
            binding.revision = -1.0;
        }
    }
    response(value).map_ok(|result| {
        binding.revision = result.get(2).as_f64().unwrap_or(binding.revision);
        Uint8Array::new(&result.get(0)).to_vec()
    })
}
