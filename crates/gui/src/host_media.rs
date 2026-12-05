//! Authorized ADF sources and file commits outside machine execution.

use crate::host_commands::DiskFile;
use save_state::disk_image::{FloppyRecording, MAX_ADF_BYTES};
use std::task::Poll;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;

#[cfg(target_arch = "wasm32")]
pub use browser::{commit, BoundAdf, DiskReads};
#[cfg(not(target_arch = "wasm32"))]
pub use native::{commit, read_native_adf, BoundAdf, DiskReads};
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop-app-tests"))]
pub use native::{delay_native_adf_acknowledgement, DelayedAdfAcknowledgement};

#[derive(Debug, Clone)]
pub struct OpenedAdf {
    pub binding: BoundAdf,
    pub bytes: Vec<u8>,
}
