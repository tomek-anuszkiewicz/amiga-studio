//! Owned prepared media and the identity of its authorized source.

use crate::machine_config::{DeviceKind, MachineConfig, VideoStandard, FLOPPY_DRIVE_COUNT};

/// A full turn of prepared magnetic cells, packed most significant bit first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparedTrack {
    Empty,
    Sector {
        clock_hz: u32,
        packed_bits: Vec<u8>,
    },
    Raw {
        bit_count: u32,
        packed_bits: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedDisk {
    pub tracks: Vec<PreparedTrack>,
    pub name: Option<String>,
}

impl PreparedDisk {
    pub(crate) fn uses_different_clock(&self, video: VideoStandard) -> bool {
        self.tracks.iter().any(|track| {
            matches!(track, PreparedTrack::Sector { clock_hz, .. } if *clock_hz != video.color_clock_hz())
        })
    }
}

/// Identity issued by the host for one provisional or accepted storage binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiskBindingId(pub u64);

/// A source in the host's collection of authorized disks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiskSource(pub u64);

/// Storage access prepared by the host for one mount candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskBinding {
    pub id: DiskBindingId,
    pub source: DiskSource,
    pub physical_id: u64,
    pub writable: bool,
    pub name: String,
}

impl DiskBinding {
    pub(crate) fn same_file(&self, other: &Self) -> bool {
        self.physical_id == other.physical_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceImage {
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct StartupDisk {
    pub id: String,
    pub prepared: Option<PreparedDisk>,
    pub name: Option<String>,
}

#[derive(Debug)]
pub struct MachineSetup {
    pub config: MachineConfig,
    pub ports: [DeviceKind; 2],
    pub drives: [bool; FLOPPY_DRIVE_COUNT],
    pub rom: Vec<u8>,
    pub disks: [Option<PreparedDisk>; FLOPPY_DRIVE_COUNT],
}

impl MachineSetup {
    pub(crate) fn disk_clock_mismatches(&self) -> [bool; FLOPPY_DRIVE_COUNT] {
        self.disks.each_ref().map(|disk| {
            disk.as_ref()
                .is_some_and(|disk| disk.uses_different_clock(self.config.video))
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod source;
#[cfg(not(target_arch = "wasm32"))]
pub use source::RomFile;
