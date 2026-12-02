//! Save file format, JSON persistence and PNG preview encoding.

pub mod disk_image;
mod encoding;
pub mod launch;
mod media;

use disk_image::DiskImageFormats;
use encoding::{Bytes, Optional, Pixels, Required};
use machine_loop::config::{A500Config, FastRamSize, SlowRamSize, FLOPPY_DRIVE_COUNT};
use machine_loop::denise::{
    frame_builder::{FrameBuilder, FRAME_BUFFER_CAPACITY},
    Denise,
};
use machine_loop::floppy::{FloppyController, FloppyDrive, FloppyRecordingProgress};
use machine_loop::physical_memory::{
    PhysicalMemory, CHIP_RAM_SIZE_512K, MAX_FAST_RAM_SIZE, SLOW_RAM_SIZE,
};
use machine_loop::{A500Machine, A500State, MachineProgress};
use media::{DiskReference, RomReference};
pub use media::{MediaSources, SavedDrive, SourceImage};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Metadata for the creation time, preview and player settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveStateHeader {
    /// Unix timestamp when the save state was created (seconds since epoch)
    pub timestamp: u64,
    /// PNG-encoded screenshot bytes captured from Denise frame builder
    #[serde(with = "encoding::preview")]
    pub screenshot_png: Vec<u8>,
    pub association: SaveAssociation,
    /// The player's requested tab positions, independent of host file access.
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Portable player association with the game and mounted library entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveAssociation {
    pub game_id: Option<String>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
}

type FileMemory = PhysicalMemory<
    Bytes<CHIP_RAM_SIZE_512K>,
    Optional<Bytes<SLOW_RAM_SIZE>>,
    Optional<Bytes<MAX_FAST_RAM_SIZE>>,
    Required<RomReference>,
>;
type FileDisplay = Denise<FrameBuilder<Pixels>>;
type SavedFloppy = FloppyController<FloppyDrive<Optional<DiskReference>>>;
type FileMachine = A500State<FileMemory, FileDisplay, SavedFloppy>;

/// File metadata and guest state. The codec validates the ROM and resolved
/// disk images before producing a full machine snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveState {
    pub header: SaveStateHeader,
    state: Box<FileMachine>,
}

#[derive(Deserialize)]
struct SaveStateFields {
    header: SaveStateHeader,
    state: Box<FileMachine>,
}

impl SaveStateFields {
    fn into_validated_save(self) -> Result<SaveState, SaveStateError> {
        let Self { header, state } = self;
        let saved = SaveState { header, state };
        saved.validate()?;
        Ok(saved)
    }
}

impl Serialize for SaveState {
    fn serialize<S: serde::Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        self.validate().map_err(serde::ser::Error::custom)?;
        let mut fields = encoder.serialize_struct("SaveState", 2)?;
        fields.serialize_field("header", &self.header)?;
        fields.serialize_field("state", &self.state)?;
        fields.end()
    }
}

impl<'de> Deserialize<'de> for SaveState {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        SaveStateFields::deserialize(decoder)?
            .into_validated_save()
            .map_err(serde::de::Error::custom)
    }
}

/// Errors that can occur during save state serialization, deserialization, or verification
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStateError {
    /// Serialization error
    SerializationFailed(String),
    /// Deserialization error
    DeserializationFailed(String),
    /// Corrupted or truncated payload
    CorruptedData(String),
    /// A required source image was missing or invalid.
    MediaUnavailable(String),
}

impl fmt::Display for SaveStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SerializationFailed(msg) => write!(f, "Save state serialization failed: {msg}"),
            Self::DeserializationFailed(msg) => {
                write!(f, "Save state deserialization failed: {msg}")
            }
            Self::CorruptedData(msg) => write!(f, "Save state corrupted: {msg}"),
            Self::MediaUnavailable(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SaveStateError {}

impl SaveState {
    /// Captures a preview and the current guest state against known source images.
    pub fn capture(machine: &A500Machine, sources: &MediaSources) -> Result<Self, SaveStateError> {
        let display = machine.denise.clone();
        let frame = &display.frame_builder;
        let screenshot_png = encode_screenshot_png(
            &frame.frame_buffer(),
            frame.width,
            frame.height,
            frame.row_stride(),
        );
        let rom = RomReference::capture(
            machine.physical_memory.kickstart_rom(),
            sources.rom.as_ref(),
        )?;
        let floppy = capture_floppy(machine, sources)?;
        let memory = machine.physical_memory.clone().map_storage(
            Bytes,
            |bank| Optional(bank.map(Bytes)),
            |bank| Optional(bank.map(Bytes)),
            |_| Required(rom),
        );
        let display =
            display.map_frame(|frame| frame.map_storage(|raster| Pixels(raster.into_vec())));
        let state = machine.capture_with_storage(memory, display, floppy);
        let saved = Self {
            header: SaveStateHeader {
                timestamp: 0,
                association: SaveAssociation::default(),
                read_only: machine.floppy.drives().map(|drive| drive.write_protected),
                description: None,
                screenshot_png,
            },
            state: Box::new(state),
        };
        saved.validate()?;
        Ok(saved)
    }

    pub fn cck(&self) -> u64 {
        self.state.cck
    }

    pub fn cpu(&self) -> &machine_loop::cpu::CpuState {
        &self.state.cpu
    }

    pub fn game_ports(&self) -> &machine_loop::game_ports::GamePorts {
        &self.state.game_ports
    }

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

    pub fn synthetic_rom(&self) -> bool {
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        rom.is_synthetic()
    }

    pub fn rom_matches(&self, bytes: &[u8]) -> bool {
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        rom.matches(bytes)
    }

    pub fn saved_drives(&self) -> [SavedDrive<'_>; FLOPPY_DRIVE_COUNT] {
        saved_drives(&self.state.floppy)
    }

    fn validate(&self) -> Result<(), SaveStateError> {
        let state = &self.state;
        let config = &state.config;
        let (chip, slow, fast, _) = state.physical_memory.storage();
        let slow_size = match config.slow_ram() {
            SlowRamSize::None => None,
            SlowRamSize::Kb512 => Some(SLOW_RAM_SIZE),
        };
        let fast_size = match config.fast_ram() {
            FastRamSize::None => None,
            FastRamSize::Mb4 => Some(MAX_FAST_RAM_SIZE),
        };
        if *config != A500Config::from_preset(config.active_preset(), config.video_standard())
            || *config != state.physical_memory.config
        {
            return Err(SaveStateError::CorruptedData(
                "Inconsistent hardware configuration".into(),
            ));
        }
        if chip.0.len() != CHIP_RAM_SIZE_512K
            || slow.0.as_ref().map(|bank| bank.0.len()) != slow_size
            || fast.0.as_ref().map(|bank| bank.0.len()) != fast_size
        {
            return Err(SaveStateError::CorruptedData(
                "RAM bank sizes do not match the hardware configuration".into(),
            ));
        }
        let frame = &state.denise.frame_builder;
        if !frame.has_geometry(config.video_standard())
            || frame.storage().0.len() != FRAME_BUFFER_CAPACITY
        {
            return Err(SaveStateError::CorruptedData(
                "Invalid frame buffer geometry".into(),
            ));
        }
        for (index, drive) in state.floppy.drives.iter().enumerate() {
            if (!drive.connected && (drive.disk_inserted || index == 0))
                || drive.disk_inserted != drive.tracks().0.is_some()
                || (!drive.disk_inserted && self.header.association.mounted[index].is_some())
            {
                return Err(SaveStateError::CorruptedData(format!(
                    "Inconsistent media for DF{index}"
                )));
            }
        }
        Ok(())
    }

    /// Serializes the complete save file to a JSON string.
    pub fn to_json(&self) -> Result<String, SaveStateError> {
        self.validate()?;
        serde_json::to_string(self).map_err(|e| SaveStateError::SerializationFailed(e.to_string()))
    }

    /// Serializes the complete save file to a pretty-printed JSON string.
    pub fn to_json_pretty(&self) -> Result<String, SaveStateError> {
        self.validate()?;
        serde_json::to_string_pretty(self)
            .map_err(|e| SaveStateError::SerializationFailed(e.to_string()))
    }

    pub fn from_json(json: &str) -> Result<Self, SaveStateError> {
        Self::from_bytes(json.as_bytes())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SaveStateError> {
        serde_json::from_slice::<SaveStateFields>(bytes)
            .map_err(deserialization_error)?
            .into_validated_save()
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

fn capture_floppy(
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

fn deserialization_error(error: serde_json::Error) -> SaveStateError {
    SaveStateError::DeserializationFailed(error.to_string())
}

/// Encodes an ARGB (0xAARRGGBB) pixel buffer into PNG bytes.
fn encode_screenshot_png(frame_buffer: &[u32], width: u32, height: u32, stride: usize) -> Vec<u8> {
    use image::ImageEncoder;
    let total_pixels = (width as usize).saturating_mul(height as usize);
    if total_pixels == 0 || frame_buffer.len() < stride.saturating_mul(height as usize) {
        return Vec::new();
    }
    let mut rgba = Vec::with_capacity(total_pixels.saturating_mul(4));
    for &pixel in frame_buffer
        .chunks_exact(stride)
        .take(height as usize)
        .flat_map(|row| &row[..width as usize])
    {
        rgba.push(((pixel >> 16) & 0xFF) as u8); // R
        rgba.push(((pixel >> 8) & 0xFF) as u8); // G
        rgba.push((pixel & 0xFF) as u8); // B
        rgba.push(((pixel >> 24) & 0xFF) as u8); // A
    }
    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    if encoder
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .is_err()
    {
        return Vec::new();
    }
    png_bytes
}
