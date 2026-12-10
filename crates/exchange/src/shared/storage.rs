//! Detached requests and results for disk reads and ordered disk publication.

#[cfg(target_arch = "wasm32")]
pub use super::bindings::Reservation;
pub use super::bindings::{BindingUpdate, BoundAdf};
#[cfg(not(target_arch = "wasm32"))]
pub use super::bindings::{FileIdentity, WriteLease};
use crate::commands::{DiskFile, StorageFailure};
use async_channel::{Receiver, Sender};
use floppy_image::DiskImageFormat;
use machine_loop::floppy::MagneticTrackSnapshot;

#[derive(Debug)]
pub struct OpenedAdf {
    pub(crate) disk_id: Option<String>,
    pub binding: BoundAdf,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct AdfRead {
    pub(crate) drive: usize,
    pub(crate) id: Option<String>,
    pub(crate) source: AdfSource,
    pub(crate) writable: bool,
    #[cfg(target_arch = "wasm32")]
    pub(crate) allow_contention: bool,
    #[cfg(target_arch = "wasm32")]
    pub(crate) expected_base: Option<String>,
    pub(crate) error_context: String,
}

#[derive(Debug)]
pub enum AdfSource {
    File(DiskFile),
    #[cfg(not(target_arch = "wasm32"))]
    Library(crate::media::LibraryDiskLocation),
    #[cfg(not(target_arch = "wasm32"))]
    Reopen(BoundAdf),
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct RomRead {
    pub(crate) sha256: String,
    pub(crate) name: Option<String>,
    pub(crate) candidates: Vec<crate::media::RomFile>,
}

#[derive(Debug)]
pub struct MediaReads {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) rom: Option<RomRead>,
    pub(crate) sources: Vec<AdfRead>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) current: Vec<BoundAdf>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) relocations: Vec<AdfRelocation>,
}

#[derive(Debug, Default)]
pub struct PreparedMedia {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) rom: Option<crate::media::SourceImage>,
    pub(crate) drives: [Option<OpenedAdf>; config::FLOPPY_DRIVE_COUNT],
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) relocations: Vec<PreparedRelocation>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct AdfRelocation {
    pub(crate) mounted_drive: Option<usize>,
    pub(crate) disk_id: String,
    pub(crate) binding: BoundAdf,
    pub(crate) destination: DiskFile,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct PreparedRelocation {
    pub(crate) mounted_drive: Option<usize>,
    pub(crate) disk_id: String,
    pub(crate) opened: Option<OpenedAdf>,
}

impl MediaReads {
    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.rom.is_some() || !self.relocations.is_empty() {
            return false;
        }
        self.sources.is_empty()
    }
}

#[derive(Debug)]
pub struct MediaReadJob {
    pub(crate) request: u64,
    pub(crate) generation: u64,
    pub(crate) reads: MediaReads,
}

#[derive(Debug)]
pub struct MediaReadResult {
    pub(crate) request: u64,
    pub(crate) generation: u64,
    pub(crate) prepared: Option<PreparedMedia>,
}

/// A single changed surface, retained in physical gate-closure order.
#[derive(Debug)]
pub struct ClosedTrack {
    mount_id: u64,
    sequence: u64,
    disk: String,
    name: String,
    snapshot: MagneticTrackSnapshot,
    binding: MountAuthorization,
    pub(crate) jobs: Sender<WriteJob>,
    pub(crate) startup: Option<WriteStartup>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) publication: Option<(Sender<()>, Receiver<()>)>,
}

impl ClosedTrack {
    pub fn mount_id(&self) -> u64 {
        self.mount_id
    }
    pub(crate) fn sequence(&self) -> u64 {
        self.sequence
    }
    pub fn disk_id(&self) -> &str {
        &self.disk
    }
    pub fn drive(&self) -> usize {
        self.snapshot.drive()
    }
    pub fn surface(&self) -> usize {
        self.snapshot.surface()
    }
    pub fn clock_hz(&self) -> u32 {
        self.snapshot.clock_hz()
    }
    pub fn impulse_positions(&self) -> &[u32] {
        self.snapshot.impulse_positions()
    }

    pub(crate) fn authorize(&self) -> Result<(), StorageFailure> {
        if !self.jobs.is_closed()
            && self.mount_id == self.binding.mount_id
            && self.disk == self.binding.disk
            && self.drive() == self.binding.drive
        {
            Ok(())
        } else {
            Err(StorageFailure::unpublished(
                "Write disk recording",
                "The original disk mount is no longer authorized",
            ))
        }
    }
}

#[derive(Clone, Debug)]
struct MountAuthorization {
    mount_id: u64,
    disk: String,
    drive: usize,
}

#[derive(Debug)]
pub struct WriteStartup {
    pub(crate) jobs: Receiver<WriteJob>,
    pub(crate) binding: Result<(BoundAdf, DiskImageFormat), String>,
}

/// Only the mount can revoke its authorization. A late event keeps the
/// original destination and cannot acquire a replacement's write access.
#[derive(Debug)]
pub struct WriteMount {
    pub(crate) id: u64,
    sequence: u64,
    name: String,
    authorization: MountAuthorization,
    jobs: Sender<WriteJob>,
    startup: Option<WriteStartup>,
}

impl WriteMount {
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    pub(crate) fn recordings(&self) -> u64 {
        self.sequence
    }

    pub(crate) fn new(
        id: u64,
        disk: String,
        name: String,
        drive: usize,
        format: Option<&DiskImageFormat>,
        binding: Option<&BoundAdf>,
    ) -> Self {
        let binding = binding
            .zip(format)
            .map(|(binding, format)| (binding.write_binding(), format.clone()))
            .ok_or_else(|| "The original disk has no authorized storage target".to_owned());
        let (jobs, receiver) = async_channel::unbounded();
        Self {
            id,
            sequence: 0,
            name,
            authorization: MountAuthorization {
                mount_id: id,
                disk,
                drive,
            },
            jobs,
            startup: Some(WriteStartup {
                jobs: receiver,
                binding,
            }),
        }
    }

    pub(crate) fn close_track(&mut self, snapshot: MagneticTrackSnapshot) -> ClosedTrack {
        self.sequence += 1;
        ClosedTrack {
            mount_id: self.id,
            sequence: self.sequence,
            disk: self.authorization.disk.clone(),
            name: self.name.clone(),
            snapshot,
            binding: self.authorization.clone(),
            jobs: self.jobs.clone(),
            startup: self.startup.take(),
            #[cfg(all(test, not(target_arch = "wasm32")))]
            publication: None,
        }
    }

    pub(crate) fn invalidate(&self) {
        self.jobs.close();
    }
}

impl Drop for WriteMount {
    fn drop(&mut self) {
        self.invalidate();
    }
}

#[derive(Debug)]
pub struct DiskWriteFinished {
    pub(crate) sequence: u64,
    pub(crate) drive: usize,
    pub(crate) mount_id: u64,
    pub(crate) binding: Option<BindingUpdate>,
    pub(crate) result: Result<Vec<u8>, StorageFailure>,
}

pub struct WriteJob {
    pub(crate) track: ClosedTrack,
    pub(crate) completed: Box<dyn FnOnce(DiskWriteFinished) + Send>,
}

impl WriteJob {
    pub(crate) fn finish(
        self,
        binding: Option<BindingUpdate>,
        result: Result<Vec<u8>, StorageFailure>,
    ) {
        let result = result.map_err(|mut failure| {
            failure.drive = Some(self.track.drive());
            failure.medium = Some(self.track.name.clone());
            failure
        });
        (self.completed)(DiskWriteFinished {
            sequence: self.track.sequence,
            drive: self.track.drive(),
            mount_id: self.track.mount_id,
            binding,
            result,
        });
    }
}
