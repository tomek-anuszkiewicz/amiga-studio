use super::{DiskFile, FloppyRecording, OpenedAdf, Poll, MAX_ADF_BYTES};
use js_sys::{Array, Uint8Array};
use wasm_bindgen::{prelude::wasm_bindgen, JsCast, JsValue};

#[derive(Debug, Clone)]
pub struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
}

impl BoundAdf {
    pub fn same_file(&self, other: &Self) -> bool {
        self.file == other.file
    }

    pub fn name(&self) -> String {
        "local ADF".into()
    }
}

#[derive(Debug, Default)]
pub struct DiskReads {
    completed: Vec<(DiskFile, Result<OpenedAdf, String>)>,
}

impl DiskReads {
    pub fn prepare(&mut self, files: Vec<DiskFile>) -> bool {
        let mut ready = true;
        for file in files {
            if self.completed.iter().any(|(existing, _)| *existing == file) {
                continue;
            }
            let DiskFile::Browser(id) = file;
            if let Poll::Ready(result) = read(id) {
                self.completed.push((file, result));
            } else {
                ready = false;
            }
        }
        ready
    }

    pub fn clear(&mut self) {
        self.completed.clear();
    }

    pub fn open(&self, file: &DiskFile) -> Result<OpenedAdf, String> {
        self.completed
            .iter()
            .find(|(source, _)| source == file)
            .map(|(_, result)| result.clone())
            .unwrap_or_else(|| Err("The browser did not read this ADF".into()))
    }
}

#[wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    fn poll_adf_read(file: u32, limit: usize) -> JsValue;
    fn poll_adf_write(
        file: u32,
        limit: usize,
        apply: &mut dyn FnMut(Uint8Array) -> JsValue,
    ) -> JsValue;
}

fn response(value: JsValue) -> Poll<Result<Array, String>> {
    if value.is_undefined() {
        return Poll::Pending;
    }
    if let Some(error) = value.as_string() {
        return Poll::Ready(Err(error));
    }
    Poll::Ready(
        value
            .dyn_into::<Array>()
            .map_err(|_| "The browser returned an invalid ADF result".into()),
    )
}

fn read(file: u32) -> Poll<Result<OpenedAdf, String>> {
    response(poll_adf_read(file, MAX_ADF_BYTES)).map_ok(|result| {
        let bytes = Uint8Array::new(&result.get(0)).to_vec();
        OpenedAdf {
            binding: BoundAdf {
                file: DiskFile::Browser(file),
                writable: result.get(1).as_bool().unwrap_or(false),
            },
            bytes,
        }
    })
}

pub fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, String>> {
    let DiskFile::Browser(id) = binding.file;
    let mut apply = |current: Uint8Array| {
        let mut bytes = current.to_vec();
        match recording.apply_to(&mut bytes) {
            Ok(()) => Uint8Array::from(bytes.as_slice()).into(),
            Err(error) => JsValue::from_str(&error),
        }
    };
    response(poll_adf_write(id, MAX_ADF_BYTES, &mut apply))
        .map_ok(|result| Uint8Array::new(&result.get(0)).to_vec())
}
