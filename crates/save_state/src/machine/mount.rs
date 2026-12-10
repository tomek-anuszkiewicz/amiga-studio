//! Prepare disk images and update the worker's mounted sources.

use super::{MediaSources, SourceImage};
use floppy_image::{prepare_with_format, DiskImageFormat};
use machine_loop::config::FLOPPY_DRIVE_COUNT;
use machine_loop::floppy::FloppyDisk;
use machine_loop::A500Machine;

/// Validated tracks and the corresponding source for subsequent player saves.
#[derive(Debug)]
pub struct PreparedDisk {
    medium: FloppyDisk,
    source: SourceImage,
    format: DiskImageFormat,
}

pub fn prepare_disk(source: SourceImage) -> Result<PreparedDisk, String> {
    let (medium, format) = prepare_with_format(&source.bytes)?;
    Ok(PreparedDisk {
        medium,
        source,
        format,
    })
}

pub fn mount(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    drive: usize,
    bytes: Option<&[u8]>,
) -> Result<(), String> {
    mount_with_name(machine, sources, drive, bytes, None)
}

/// Mounts an ADF and records the frontend's source locator for file saves.
pub fn mount_with_name(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    index: usize,
    bytes: Option<&[u8]>,
    locator: Option<&str>,
) -> Result<(), String> {
    let disk = bytes
        .map(|bytes| {
            prepare_disk(SourceImage {
                name: locator.map(str::to_owned),
                bytes: bytes.to_vec(),
            })
        })
        .transpose()?;
    mount_prepared(machine, sources, index, disk).map(|_| ())
}

/// Install a validated medium after preparation of the whole startup assignment.
pub fn mount_prepared(
    machine: &mut A500Machine,
    sources: &mut MediaSources,
    index: usize,
    disk: Option<PreparedDisk>,
) -> Result<Option<DiskImageFormat>, String> {
    if index >= FLOPPY_DRIVE_COUNT {
        return Err("Invalid drive number".into());
    }
    if !machine.floppy.drive(index).connected {
        return if disk.is_some() {
            Err("Drive is disconnected; edit the configuration".into())
        } else {
            Ok(None)
        };
    }
    machine.floppy.finish_floppy_recording(index);
    let mut drive = machine.floppy.drive_mut(index);
    if let Some(disk) = disk {
        drive.insert_disk(disk.medium);
        sources.disks[index] = Some(disk.source);
        Ok(Some(disk.format))
    } else {
        drive.eject_disk();
        sources.disks[index] = None;
        Ok(None)
    }
}
