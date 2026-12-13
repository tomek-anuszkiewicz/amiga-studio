//! Install prepared magnetic media and track its source identity.

use super::{DiskSource, MediaSources};
use machine_loop::config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use machine_loop::floppy::{FloppyDisk, Track};
use machine_loop::A500Machine;

/// A detached disk with its source locator and validated track geometry.
#[derive(Debug, Clone)]
pub struct PreparedDisk {
    medium: FloppyDisk,
    source: DiskSource,
}

impl PreparedDisk {
    pub fn from_tracks(tracks: Vec<Track>, locator: Option<String>) -> Result<Self, String> {
        Ok(Self {
            medium: FloppyDisk::from_tracks(tracks)?,
            source: DiskSource { locator },
        })
    }

    pub fn locator(&self) -> Option<&str> {
        self.source.locator.as_deref()
    }

    pub(super) fn source(&self) -> &DiskSource {
        &self.source
    }

    pub(crate) fn into_tracks(mut self, video: VideoStandard) -> Vec<Track> {
        self.medium.prepare_for_video(video);
        self.medium.into_tracks()
    }
}

/// Validates the installation before changing the drive or its source.
pub fn mount_prepared(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    index: usize,
    disk: Option<PreparedDisk>,
) -> Result<(), String> {
    if index >= FLOPPY_DRIVE_COUNT {
        return Err("Invalid drive number".into());
    }
    if !machine.floppy.drive(index).connected {
        return if disk.is_some() {
            Err("Drive is disconnected; edit the configuration".into())
        } else {
            Ok(())
        };
    }
    machine.floppy.finish_floppy_recording(index);
    let mut drive = machine.floppy.drive_mut(index);
    if let Some(disk) = disk {
        drive.insert_disk(disk.medium);
        sources.disks[index] = Some(disk.source);
    } else {
        drive.eject_disk();
        sources.disks[index] = None;
    }
    Ok(())
}
