//! Authorized ADF sources and file commits outside machine execution.

use crate::host_commands::DiskFile;
use debugger::launch::{FloppyRecording, MAX_ADF_BYTES};
use std::task::Poll;

#[derive(Debug, Clone)]
pub(super) struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
    #[cfg(not(target_arch = "wasm32"))]
    path: std::path::PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    identity: native::FileIdentity,
}

impl BoundAdf {
    pub fn same_file(&self, other: &Self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.identity == other.identity;
        #[cfg(target_arch = "wasm32")]
        return self.file == other.file;
    }

    pub fn name(&self) -> String {
        match &self.file {
            #[cfg(not(target_arch = "wasm32"))]
            DiskFile::Native(path) => path.display().to_string(),
            #[cfg(target_arch = "wasm32")]
            DiskFile::Browser(_) => "local ADF".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct OpenedAdf {
    pub binding: BoundAdf,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default)]
pub(super) struct DiskReads {
    #[cfg(target_arch = "wasm32")]
    completed: Vec<(DiskFile, Result<OpenedAdf, String>)>,
}

impl DiskReads {
    #[cfg(target_arch = "wasm32")]
    pub fn prepare(&mut self, files: Vec<DiskFile>) -> bool {
        let mut ready = true;
        for file in files {
            if self.completed.iter().any(|(existing, _)| *existing == file) {
                continue;
            }
            let DiskFile::Browser(id) = file;
            if let Poll::Ready(result) = browser::read(id) {
                self.completed.push((file, result));
            } else {
                ready = false;
            }
        }
        ready
    }

    #[cfg(target_arch = "wasm32")]
    pub fn clear(&mut self) {
        self.completed.clear();
    }

    pub fn open(&self, file: &DiskFile) -> Result<OpenedAdf, String> {
        #[cfg(not(target_arch = "wasm32"))]
        return native::read(file).map_err(|error| error.to_string());
        #[cfg(target_arch = "wasm32")]
        return self
            .completed
            .iter()
            .find(|(source, _)| source == file)
            .map(|(_, result)| result.clone())
            .unwrap_or_else(|| Err("The browser did not read this ADF".into()));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_native_adf(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    native::adf_bytes(std::fs::File::open(path)?)
}

pub(super) fn commit(
    binding: &mut BoundAdf,
    recording: &FloppyRecording,
) -> Poll<Result<Vec<u8>, String>> {
    #[cfg(not(target_arch = "wasm32"))]
    return Poll::Ready(native::commit(binding, recording));
    #[cfg(target_arch = "wasm32")]
    return browser::commit(binding, recording);
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{BoundAdf, DiskFile, FloppyRecording, OpenedAdf, MAX_ADF_BYTES};
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};

    /// Keep the identity fields instead of a handle so Windows can move a game
    /// directory while an ADF from that directory remains mounted.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct FileIdentity {
        volume: u64,
        index: u64,
        created: Option<std::time::SystemTime>,
    }

    impl FileIdentity {
        fn read(file: &File) -> io::Result<Self> {
            let metadata = file.metadata()?;
            #[cfg(windows)]
            let (volume, index) = {
                let info = winapi_util::file::information(winapi_util::HandleRef::from_file(file))?;
                (info.volume_serial_number(), info.file_index())
            };
            #[cfg(unix)]
            let (volume, index) = {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            };
            Ok(Self {
                volume,
                index,
                created: metadata.created().ok(),
            })
        }
    }

    pub(super) fn read(source: &DiskFile) -> io::Result<OpenedAdf> {
        let DiskFile::Native(chosen_path) = source;
        let path = chosen_path.canonicalize()?;
        let (file, writable) = open(&path)?;
        let identity = FileIdentity::read(&file)?;
        Ok(OpenedAdf {
            binding: BoundAdf {
                file: source.clone(),
                path,
                identity,
                writable,
            },
            bytes: adf_bytes(file)?,
        })
    }

    fn open(path: &std::path::Path) -> io::Result<(File, bool)> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The ADF path does not identify a regular file",
            ));
        }
        let writable =
            !metadata.permissions().readonly() && OpenOptions::new().write(true).open(path).is_ok();
        Ok((file, writable))
    }

    pub(super) fn adf_bytes(file: File) -> io::Result<Vec<u8>> {
        let length = file.metadata()?.len();
        if length > MAX_ADF_BYTES as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ADF exceeds the input limit",
            ));
        }
        let mut bytes = Vec::with_capacity(length as usize);
        file.take(MAX_ADF_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_ADF_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ADF exceeds the input limit",
            ));
        }
        Ok(bytes)
    }

    pub(super) fn commit(
        binding: &mut BoundAdf,
        recording: &FloppyRecording,
    ) -> Result<Vec<u8>, String> {
        let path = &binding.path;
        let (file, writable) = open(path).map_err(|error| error.to_string())?;
        let current = FileIdentity::read(&file).map_err(|error| error.to_string())?;
        if current != binding.identity {
            return Err("The mounted file was replaced at its original location".into());
        }
        if !writable {
            return Err("The file does not allow writing".into());
        }
        let permissions = file
            .metadata()
            .map_err(|error| error.to_string())?
            .permissions();
        let mut bytes = adf_bytes(file).map_err(|error| error.to_string())?;
        recording.apply_to(&mut bytes)?;
        let directory = path.parent().ok_or("The ADF has no parent directory")?;
        let mut staged =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        staged
            .write_all(&bytes)
            .map_err(|error| error.to_string())?;
        fs::set_permissions(staged.path(), permissions).map_err(|error| error.to_string())?;
        staged
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        let replacement =
            FileIdentity::read(staged.as_file()).map_err(|error| error.to_string())?;
        let still_current = File::open(path)
            .and_then(|file| FileIdentity::read(&file))
            .map_err(|error| error.to_string())?;
        if still_current != current {
            return Err("The mounted file was replaced before publishing the update".into());
        }
        // Windows can carry the old creation time over to an atomic replacement.
        let published = staged
            .persist(path)
            .map_err(|error| error.error.to_string())?;
        binding.identity = FileIdentity::read(&published).unwrap_or(replacement);
        Ok(bytes)
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{BoundAdf, DiskFile, FloppyRecording, OpenedAdf, Poll, MAX_ADF_BYTES};
    use js_sys::{Array, Uint8Array};
    use wasm_bindgen::{prelude::wasm_bindgen, JsCast, JsValue};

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

    pub(super) fn read(file: u32) -> Poll<Result<OpenedAdf, String>> {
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

    pub(super) fn commit(
        binding: &BoundAdf,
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
}
