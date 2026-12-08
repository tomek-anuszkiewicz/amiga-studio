//! Owned media values and validation of selected image bytes.

use crate::machine_config::{DeviceKind, MachineConfig, FLOPPY_DRIVE_COUNT};

pub const MAX_ADF_BYTES: usize = save_state::disk_image::MAX_ADF_BYTES;

pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    save_state::disk_image::validate_adf(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceImage {
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

impl SourceImage {
    pub(crate) fn into_core(self) -> save_state::SourceImage {
        save_state::SourceImage {
            name: self.name,
            bytes: self.bytes,
        }
    }
}

/// An authorized source supplied by the frontend. Browser IDs name handles
/// owned by JavaScript on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskFile {
    #[cfg(not(target_arch = "wasm32"))]
    Native(std::path::PathBuf),
    #[cfg(target_arch = "wasm32")]
    Browser(u32),
}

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

impl MachineSetup {
    pub(crate) fn into_core(self) -> save_state::launch::MachineSetup {
        save_state::launch::MachineSetup {
            config: self.config.into_core(),
            ports: self.ports.map(DeviceKind::into_core),
            drives: self.drives,
            rom: self.rom,
            disks: self.disks,
        }
    }
}
