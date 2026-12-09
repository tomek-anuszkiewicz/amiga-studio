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
#[cfg(target_arch = "wasm32")]
pub use browser::release_inactive_reservations;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;
#[cfg(not(target_arch = "wasm32"))]
pub use native::read_native_adf;
pub use platform::{BindingUpdate, BoundAdf};
#[cfg(not(target_arch = "wasm32"))]
use save_state::disk_image::MAX_ADF_BYTES;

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

#[derive(Debug)]
pub struct AdfReads {
    pub(crate) sources: Vec<AdfRead>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) current: Vec<BoundAdf>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) relocations: Vec<AdfRelocation>,
}

#[derive(Debug, Default)]
pub struct PreparedAdfs {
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

impl AdfReads {
    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if !self.relocations.is_empty() {
            return false;
        }
        self.sources.is_empty()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn read_on_host(
        self,
        relocation_errors: &mut Vec<String>,
    ) -> Result<PreparedAdfs, String> {
        let mut prepared = PreparedAdfs::default();
        for source in self.sources {
            let mut opened = (|| {
                let (file, writable) = match source.source {
                    AdfSource::File(file) => (file, source.writable),
                    AdfSource::Reopen(binding) => return binding.reopen_on_host(),
                    AdfSource::Library(game) => {
                        let game = game.current()?;
                        let disk = game
                            .manifest
                            .disks
                            .iter()
                            .find(|disk| Some(&disk.id) == source.id.as_ref())
                            .ok_or("This disk is missing from the game's manifest")?;
                        (
                            DiskFile::native(disk.asset_path(&game.directory)?),
                            disk.allow_writing,
                        )
                    }
                };
                native::open_on_host(&file, writable, self.current.iter())
            })()
            .map_err(|error: String| format!("{}: {error}", source.error_context))?;
            opened.disk_id = source.id;
            prepared.drives[source.drive] = Some(opened);
        }
        for entry in self.relocations {
            let name = entry.binding.name();
            let opened = match entry.binding.relocate_on_host(entry.destination) {
                Ok(opened) => Some(opened),
                Err(cause) => {
                    relocation_errors.push(format!("Could not open the moved ADF {name}: {cause}"));
                    None
                }
            };
            prepared.relocations.push(PreparedRelocation {
                mounted_drive: entry.mounted_drive,
                disk_id: entry.disk_id,
                opened,
            });
        }
        Ok(prepared)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) async fn read_on_host(self) -> Result<PreparedAdfs, String> {
        let mut prepared = PreparedAdfs::default();
        for source in self.sources {
            let AdfSource::File(file) = source.source;
            let mut opened = browser::open_on_host(&file, source.writable, source.allow_contention)
                .await
                .map_err(|error| format!("{}: {error}", source.error_context))?;
            opened.disk_id = source.id;
            prepared.drives[source.drive] = Some(opened);
        }
        Ok(prepared)
    }
}

#[derive(Debug)]
pub struct AdfJob {
    pub(crate) request: u64,
    pub(crate) generation: u64,
    pub(crate) reads: AdfReads,
}

#[derive(Debug)]
pub struct AdfResult {
    pub(crate) request: u64,
    pub(crate) generation: u64,
    pub(crate) prepared: Option<PreparedAdfs>,
}

pub fn append_preparation_failures(
    reply: &mut crate::host_commands::HostReply,
    mut errors: Vec<String>,
) {
    if errors.is_empty() {
        return;
    }
    if let Err(worker) = &reply.value {
        errors.extend(worker.lines().map(str::to_owned));
    }
    errors.sort();
    errors.dedup();
    reply.value = Err(errors.join("\n"));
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
    binding: Result<(BoundAdf, DiskImageFormat), String>,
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
        if let Err(failure) = job.track.authorize() {
            job.finish(None, Err(failure));
            return;
        }
        if let Err(error) = jobs.try_send(job) {
            error.into_inner().finish(
                None,
                Err(StorageFailure::unpublished(
                    "Write disk recording",
                    "The original disk mount is no longer authorized",
                )),
            );
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(startup) = startup {
            platform::start(startup);
        }
        #[cfg(target_arch = "wasm32")]
        browser::PageWriter::schedule(&mut self.writers[drive], startup);
    }
}
