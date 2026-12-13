//! Detached media assertions and save documents for native GUI fixtures.

use super::MachineObservation;
use crate::inspection::CpuInspection;
use crate::machine_config::{A500Preset, FLOPPY_DRIVE_COUNT};
use crate::media::{MachineSetup, PreparedDisk, PreparedTrack, SourceImage};
use crate::save_metadata::{SaveAssociation, SaveMetadata};
use crate::worker::machine::tracks_match;
use machine_loop::floppy::FloppyDrive;
use std::borrow::Cow;

#[derive(Debug)]
pub struct DriveObservation<'a>(&'a FloppyDrive);

impl MachineObservation {
    pub fn active_preset(&self) -> A500Preset {
        A500Preset::from_core(self.0.config.active_preset())
    }

    pub fn same_configuration(&self, other: &Self) -> bool {
        self.0.config == other.0.config
    }

    pub fn kickstart_rom(&self) -> &[u8] {
        self.0.physical_memory.kickstart_rom()
    }

    pub fn drive(&self, index: usize) -> DriveObservation<'_> {
        DriveObservation(&self.0.floppy.drives[index])
    }

    pub fn same_drives(&self, other: &Self) -> bool {
        self.0.floppy.drives == other.0.floppy.drives
    }

    pub fn picture(&self) -> PictureObservation<'_> {
        let frame = &self.0.denise.frame_builder;
        PictureObservation {
            width: frame.width,
            height: frame.height,
            stride: frame.row_stride(),
            pixels: frame.frame_buffer(),
        }
    }

    pub fn same_video_state(&self, other: &Self) -> bool {
        self.0.denise == other.0.denise
    }

    pub fn disk_dma(&self) -> DiskDmaObservation {
        DiskDmaObservation {
            active: self.0.paula.dma_active,
            length: self.0.paula.dsklen,
            pointer: self.0.agnus.dskpt,
        }
    }

    pub fn same_disk_transfer(&self, other: &Self) -> bool {
        self.0.paula.disk == other.0.paula.disk
    }
}

#[derive(Debug)]
pub struct PictureObservation<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub pixels: Cow<'a, [u32]>,
}

#[derive(Debug)]
pub struct DiskDmaObservation {
    pub active: bool,
    pub length: u16,
    pub pointer: u32,
}

impl DriveObservation<'_> {
    pub fn connected(&self) -> bool {
        self.0.connected
    }

    pub fn inserted(&self) -> bool {
        self.0.disk_inserted
    }

    pub fn same_tracks(&self, other: &Self) -> bool {
        self.0.tracks() == other.0.tracks()
    }

    /// Compares the exact tracks with the prepared fixture, including an empty drive.
    pub fn matches_prepared_tracks(&self, disk: Option<&PreparedDisk>) -> Result<bool, String> {
        let (actual, expected) = match (self.0.tracks(), disk) {
            (None, None) => return Ok(true),
            (Some(actual), Some(expected)) => (actual, &expected.tracks),
            _ => return Ok(false),
        };
        if actual.len() != expected.len() {
            return Ok(false);
        }
        let expected: Vec<_> = expected
            .iter()
            .cloned()
            .map(PreparedTrack::into_core)
            .collect::<Result<_, _>>()?;
        Ok(actual
            .iter()
            .zip(expected)
            .all(|(track, expected)| tracks_match(track, &expected)))
    }
}

#[derive(Debug, PartialEq)]
pub struct TestSave {
    pub header: SaveMetadata,
    save: save_state::SaveState,
}

impl TestSave {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let saved = save_state::SaveState::from_bytes(bytes).map_err(|error| error.to_string())?;
        Ok(Self::from_core(saved))
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        Self::from_bytes(json.as_bytes())
    }

    pub fn prepare(
        setup: MachineSetup,
        association: SaveAssociation,
        d7: u32,
    ) -> Result<Self, String> {
        let mut prepared = setup.into_core()?.prepare()?;
        prepared.machine.cpu.state.set_d_long(7, d7);
        let save = save_state::SaveState::capture(&prepared.machine, &prepared.sources)
            .map_err(|error| error.to_string())?;
        let mut save = Self::from_core(save);
        save.header.association = association;
        Ok(save)
    }

    pub fn synthetic(association: SaveAssociation, d7: u32) -> Result<Self, String> {
        let mut session = debugger::DebuggerSession::new();
        session.machine.cpu.state.set_d_long(7, d7);
        let save = save_state::SaveState::capture(&session.machine, &session.sources)
            .map_err(|error| error.to_string())?;
        let mut save = Self::from_core(save);
        save.header.association = association;
        Ok(save)
    }

    fn from_core(mut save: save_state::SaveState) -> Self {
        let header = std::mem::replace(&mut save.header, to_saved_header(SaveMetadata::default()));
        Self {
            header: SaveMetadata::from_core(header),
            save,
        }
    }

    pub fn cpu(&self) -> CpuInspection {
        CpuInspection::capture(self.save.cpu())
    }

    pub fn cck(&self) -> u64 {
        self.save.cck()
    }

    pub fn port_inputs(&self) -> super::PortInputs {
        super::PortInputs::from_core(self.save.game_ports())
    }

    pub fn rom_matches(&self, bytes: &[u8]) -> bool {
        self.save.rom_matches(bytes)
    }

    pub fn inserted_disks(&self) -> [bool; FLOPPY_DRIVE_COUNT] {
        self.save.saved_drives().map(|drive| drive.inserted)
    }

    pub fn restore(self, sources: TestMediaSources) -> Result<MachineObservation, String> {
        let mut disks: [_; FLOPPY_DRIVE_COUNT] = Default::default();
        for (drive, disk) in sources.disks.into_iter().enumerate() {
            disks[drive] = disk.map(PreparedDisk::into_core).transpose()?;
        }
        let sources = save_state::RestoreSources {
            rom: sources.rom.map(SourceImage::into_core),
            disks,
        };
        let mut save = self.save;
        save.header = to_saved_header(self.header);
        save.restore(sources)
            .map(MachineObservation)
            .map_err(|error| error.to_string())
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.serialize(save_state::SaveState::to_json)
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        self.serialize(save_state::SaveState::to_json_pretty)
    }

    fn serialize(
        &self,
        encode: fn(&save_state::SaveState) -> Result<String, save_state::SaveStateError>,
    ) -> Result<String, String> {
        let mut save = self.save.clone();
        save.header = to_saved_header(self.header.clone());
        encode(&save).map_err(|error| error.to_string())
    }
}

#[derive(Debug)]
pub struct TestMediaSources {
    pub rom: Option<SourceImage>,
    pub disks: [Option<PreparedDisk>; FLOPPY_DRIVE_COUNT],
}

fn to_saved_header(metadata: SaveMetadata) -> save_state::SaveStateHeader {
    save_state::SaveStateHeader {
        timestamp: metadata.timestamp,
        screenshot_png: metadata.screenshot_png,
        association: metadata.association.into_core(),
        read_only: metadata.read_only,
        description: metadata.description,
    }
}
