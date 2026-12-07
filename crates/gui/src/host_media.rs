//! Authorized ADF sources and file commits outside machine execution.

use crate::host_commands::DiskFile;
use save_state::disk_image::FloppyRecording;
#[cfg(not(target_arch = "wasm32"))]
use save_state::disk_image::MAX_ADF_BYTES;
use std::task::Poll;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;

#[cfg(target_arch = "wasm32")]
pub use browser::{commit, BoundAdf, DiskReads};
#[cfg(not(target_arch = "wasm32"))]
pub use native::{commit, read_native_adf, BoundAdf, DiskReads};

#[derive(Debug)]
pub struct OpenedAdf {
    pub binding: BoundAdf,
    pub bytes: Vec<u8>,
}
