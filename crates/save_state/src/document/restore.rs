//! Build a machine snapshot from the saved state and current source images.

use super::encoding::{Optional, Required};
use super::references::{DiskReference, SavedDrive};
use super::{SaveState, SaveStateError};
use crate::machine::{MediaSources, SourceImage};
use floppy_image::DiskImageFormats;
use machine_loop::config::FLOPPY_DRIVE_COUNT;
use machine_loop::floppy::{FloppyController, FloppyDrive, FloppyRecordingProgress};
use machine_loop::{A500Machine, A500State, MachineProgress};

pub(super) type SavedFloppy = FloppyController<FloppyDrive<Optional<DiskReference>>>;

impl SaveState {
    /// Validates the ROM and rebuilds disks from the sources resolved for each drive.
    /// Restores drive state without generating insertion edges.
    pub fn restore(self, sources: &MediaSources) -> Result<Box<A500State>, SaveStateError> {
        self.restore_with_disk_formats(sources)
            .map(|(state, _)| state)
    }

    pub fn restore_with_disk_formats(
        self,
        sources: &MediaSources,
    ) -> Result<(Box<A500State>, DiskImageFormats), SaveStateError> {
        self.validate()?;
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        let rom = rom.restore(sources.rom.as_ref())?;
        let (floppy, formats) = restore_floppy(&self.state.floppy, sources)?;
        Ok((
            Box::new(self.state.map_storage(
                |memory| {
                    memory.map_storage(
                        |chip| chip.0,
                        |bank| bank.0.map(|bytes| bytes.0),
                        |bank| bank.0.map(|bytes| bytes.0),
                        |_| rom,
                    )
                },
                |denise| denise.map_frame(|frame| frame.map_storage(|pixels| pixels.0.into())),
                |_| floppy,
            )),
            formats,
        ))
    }

    pub fn saved_drives(&self) -> [SavedDrive<'_>; FLOPPY_DRIVE_COUNT] {
        saved_drives(&self.state.floppy)
    }
}

/// Manual player progress retains resident state, disk references and physically written samples.
#[derive(Debug, Clone)]
pub struct ManualProgress {
    state: Box<MachineProgress<SavedFloppy>>,
    recording: FloppyRecordingProgress,
    rom: Option<SourceImage>,
}

impl ManualProgress {
    pub fn capture(machine: &A500Machine, sources: &MediaSources) -> Result<Self, SaveStateError> {
        Ok(Self {
            state: Box::new(machine.capture_progress(capture_floppy(machine, sources)?)),
            recording: machine.floppy.floppy_recording_progress(),
            rom: sources.rom.clone(),
        })
    }

    pub fn saved_drives(&self) -> [SavedDrive<'_>; FLOPPY_DRIVE_COUNT] {
        saved_drives(&self.state.floppy)
    }

    pub fn rom_source(&self) -> Option<&SourceImage> {
        self.rom.as_ref()
    }

    pub fn restore(&self, sources: &MediaSources) -> Result<Box<A500State>, SaveStateError> {
        self.restore_with_disk_formats(sources)
            .map(|(state, _)| state)
    }

    pub fn restore_with_disk_formats(
        &self,
        sources: &MediaSources,
    ) -> Result<(Box<A500State>, DiskImageFormats), SaveStateError> {
        let (mut floppy, formats) = restore_floppy(&self.state.floppy, sources)?;
        floppy.restore_manual_recording_progress(self.recording.clone());
        Ok((
            Box::new((*self.state).clone().map_storage(
                |memory| memory,
                |display| display,
                |_| floppy,
            )),
            formats,
        ))
    }
}

fn saved_drives(floppy: &SavedFloppy) -> [SavedDrive<'_>; FLOPPY_DRIVE_COUNT] {
    floppy.drives.each_ref().map(|drive| SavedDrive {
        inserted: drive.disk_inserted,
        locator: drive.tracks().0.as_ref().and_then(DiskReference::locator),
    })
}

pub(super) fn capture_floppy(
    machine: &A500Machine,
    sources: &MediaSources,
) -> Result<SavedFloppy, SaveStateError> {
    let mut disks: [_; FLOPPY_DRIVE_COUNT] = std::array::from_fn(|_| None);
    for (index, source) in sources.disks.iter().enumerate() {
        if let Some(tracks) = machine.floppy.tracks(index) {
            disks[index] = Some(DiskReference::capture(
                index,
                tracks.len(),
                source.as_ref(),
            )?);
        }
    }
    Ok(machine
        .floppy
        .with_track_storage(|index| Optional(disks[index].take())))
}

fn restore_floppy(
    floppy: &SavedFloppy,
    sources: &MediaSources,
) -> Result<(FloppyController, DiskImageFormats), SaveStateError> {
    let mut formats = DiskImageFormats::default();
    let mut disks: [_; FLOPPY_DRIVE_COUNT] = std::array::from_fn(|_| None);
    for (index, (drive, source)) in floppy.drives.iter().zip(&sources.disks).enumerate() {
        if let Some(reference) = &drive.tracks().0 {
            let (tracks, format) = reference.restore(index, source.as_ref())?;
            disks[index] = Some(tracks);
            formats[index] = Some(format);
        }
    }
    Ok((
        floppy.with_track_storage(|index| disks[index].take()),
        formats,
    ))
}
