//! Build a machine snapshot from the saved state and prepared media.

use super::encoding::{Optional, Required};
use super::references::{DiskReference, SavedDrive};
use super::{SaveState, SaveStateError};
use crate::machine::{MediaSources, PreparedDisk, RestoreSources, SourceImage};
use machine_loop::config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use machine_loop::floppy::{FloppyController, FloppyDrive, FloppyRecordingProgress};
use machine_loop::{A500Machine, A500State, MachineProgress};

pub(super) type SavedFloppy = FloppyController<FloppyDrive<Optional<DiskReference>>>;

impl SaveState {
    /// Validates the ROM and adopts the disks already resolved for each drive.
    /// Restores drive state without generating insertion edges.
    pub fn restore(self, sources: RestoreSources) -> Result<Box<A500State>, SaveStateError> {
        self.validate()?;
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        let rom = rom.restore(sources.rom.as_ref())?;
        let floppy = restore_floppy(&self.state.floppy, self.video_standard(), sources.disks)?;
        Ok(Box::new(self.state.map_storage(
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
        )))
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

    pub fn video_standard(&self) -> VideoStandard {
        self.state.config.video_standard()
    }

    pub fn restore(&self, sources: RestoreSources) -> Result<Box<A500State>, SaveStateError> {
        let mut floppy = restore_floppy(&self.state.floppy, self.video_standard(), sources.disks)?;
        floppy.restore_manual_recording_progress(self.recording.clone());
        Ok(Box::new((*self.state).clone().map_storage(
            |memory| memory,
            |display| display,
            |_| floppy,
        )))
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
    video: VideoStandard,
    sources: [Option<PreparedDisk>; FLOPPY_DRIVE_COUNT],
) -> Result<FloppyController, SaveStateError> {
    let mut disks: [_; FLOPPY_DRIVE_COUNT] = std::array::from_fn(|_| None);
    for (index, (drive, source)) in floppy.drives.iter().zip(sources).enumerate() {
        if let Some(reference) = &drive.tracks().0 {
            disks[index] = Some(reference.restore(index, video, source)?);
        }
    }
    Ok(floppy.with_track_storage(|index| disks[index].take()))
}
