//! Authorized disk sources and ordered publication of closed magnetic tracks.

use crate::host_commands::{DiskFile, StorageFailure};
use async_channel::{Receiver, Sender};
use machine_loop::floppy::MagneticTrackSnapshot;
use save_state::disk_image::DiskImageFormat;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
use browser as platform;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;
#[cfg(not(target_arch = "wasm32"))]
pub use native::read_native_adf;
pub use platform::{BindingUpdate, BoundAdf, DiskReads};
#[cfg(not(target_arch = "wasm32"))]
use save_state::disk_image::MAX_ADF_BYTES;

#[derive(Debug)]
pub struct OpenedAdf {
    pub binding: BoundAdf,
    pub bytes: Vec<u8>,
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
    jobs: Sender<WriteJob>,
    startup: Option<WriteStartup>,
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

    fn authorize(&self) -> Result<(), StorageFailure> {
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
struct WriteStartup {
    jobs: Receiver<WriteJob>,
    binding: Result<(platform::WriteBinding, DiskImageFormat), String>,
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

struct WriteJob {
    track: ClosedTrack,
    completed: Box<dyn FnOnce(DiskWriteFinished) + Send>,
}

impl WriteJob {
    fn finish(self, binding: Option<BindingUpdate>, result: Result<Vec<u8>, StorageFailure>) {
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

/// Each active binding owns its own storage task and ordered attempts.
/// Dropping the last mount or event sender releases its file reservation.
#[derive(Default, Debug)]
pub struct DiskWriteService {
    #[cfg(target_arch = "wasm32")]
    writers: [Option<browser::PageWriter>; crate::machine_config::FLOPPY_DRIVE_COUNT],
}

impl DiskWriteService {
    pub(crate) fn submit(
        &mut self,
        mut track: ClosedTrack,
        complete: impl FnOnce(DiskWriteFinished) + Send + 'static,
    ) {
        let jobs = track.jobs.clone();
        let startup = track.startup.take();
        #[cfg(target_arch = "wasm32")]
        let drive = track.drive();
        let job = WriteJob {
            track,
            completed: Box::new(complete),
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(startup) = startup {
            platform::start(startup);
        }
        if let Err(error) = jobs.try_send(job) {
            error.into_inner().finish(
                None,
                Err(StorageFailure::unpublished(
                    "Write disk recording",
                    "The original disk mount is no longer authorized",
                )),
            );
            #[cfg(target_arch = "wasm32")]
            return;
        }
        #[cfg(target_arch = "wasm32")]
        browser::PageWriter::schedule(&mut self.writers[drive], startup);
    }
}
