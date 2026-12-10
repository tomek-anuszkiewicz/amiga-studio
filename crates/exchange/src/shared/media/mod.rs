//! Owned media values and validation of selected image bytes.

use crate::machine_config::{DeviceKind, MachineConfig, FLOPPY_DRIVE_COUNT};

pub const MAX_ADF_BYTES: usize = floppy_image::MAX_ADF_BYTES;

pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    floppy_image::validate_adf(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceImage {
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

mod source;
pub use source::DiskFile;
#[cfg(not(target_arch = "wasm32"))]
pub use source::{LibraryDiskLocation, LibraryGameLocation};

#[derive(Debug)]
pub struct StartupDisk {
    pub id: String,
    pub bytes: Option<Vec<u8>>,
    pub name: Option<String>,
}

#[derive(Debug)]
pub struct MachineSetup {
    pub config: MachineConfig,
    pub ports: [DeviceKind; 2],
    pub drives: [bool; FLOPPY_DRIVE_COUNT],
    pub rom: Vec<u8>,
    pub disks: [Option<Vec<u8>>; FLOPPY_DRIVE_COUNT],
}

#[cfg(not(target_arch = "wasm32"))]
pub use source::RomFile;
