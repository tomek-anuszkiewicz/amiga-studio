//! Authorized disk sources and ordered publication of closed magnetic tracks.

use crate::commands::{DiskFile, StorageFailure};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
use crate::shared::storage::Reservation;
use crate::shared::storage::{
    AdfSource, BindingUpdate, BoundAdf, ClosedTrack, DiskWriteFinished, MediaReads, OpenedAdf,
    PreparedMedia, WriteJob, WriteStartup,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::shared::storage::{FileIdentity, PreparedRelocation, WriteLease};
#[cfg(target_arch = "wasm32")]
pub use browser::release_inactive_reservations;
#[cfg(not(target_arch = "wasm32"))]
use floppy_image::MAX_ADF_BYTES;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;
#[cfg(not(target_arch = "wasm32"))]
pub use native::read_native_adf;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{read_native_kickstart, same_native_file};

impl MediaReads {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn read_on_host(
        self,
        relocation_errors: &mut Vec<String>,
    ) -> Result<PreparedMedia, String> {
        let mut prepared = PreparedMedia {
            rom: self.rom.map(|rom| rom.read_on_host()).transpose()?,
            ..PreparedMedia::default()
        };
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
    pub(crate) async fn read_on_host(self) -> Result<PreparedMedia, String> {
        let mut prepared = PreparedMedia::default();
        for source in self.sources {
            let AdfSource::File(file) = source.source;
            let mut opened = browser::open_on_host(
                &file,
                source.writable,
                source.allow_contention,
                source.expected_base.as_deref(),
            )
            .await
            .map_err(|error| format!("{}: {error}", source.error_context))?;
            opened.disk_id = source.id;
            prepared.drives[source.drive] = Some(opened);
        }
        Ok(prepared)
    }
}

pub fn append_preparation_failures(
    reply: &mut crate::commands::HostReply,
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
