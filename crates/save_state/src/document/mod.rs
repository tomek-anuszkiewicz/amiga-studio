//! Save file structure, validation, JSON and PNG previews.

mod encoding;
mod references;
mod restore;

use crate::machine::MediaSources;
use encoding::{Bytes, Optional, Pixels, Required};
use machine_loop::config::{
    A500Config, FastRamSize, SlowRamSize, VideoStandard, FLOPPY_DRIVE_COUNT,
};
use machine_loop::denise::{
    frame_builder::{FrameBuilder, FRAME_BUFFER_CAPACITY},
    Denise,
};
use machine_loop::physical_memory::{
    PhysicalMemory, CHIP_RAM_SIZE_512K, MAX_FAST_RAM_SIZE, SLOW_RAM_SIZE,
};
use machine_loop::{A500Machine, A500State};
use references::RomReference;
pub use references::SavedDrive;
pub use restore::ManualProgress;
use restore::{capture_floppy, SavedFloppy};
use serde::{Deserialize, Serialize};
use serde_json::value::{to_raw_value, RawValue};
use std::collections::BTreeMap;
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

/// Reads catalog metadata without decoding the machine payload.
pub fn read_metadata(bytes: &[u8]) -> Result<SaveStateHeader, SaveStateError> {
    #[derive(Deserialize)]
    struct Metadata {
        header: SaveStateHeader,
    }

    serde_json::from_slice::<Metadata>(bytes)
        .map(|document| document.header)
        .map_err(deserialization_error)
}

/// Changes the optional description and preserves all other document values.
pub fn replace_description(bytes: &[u8], text: &str) -> Result<Vec<u8>, SaveStateError> {
    let mut document: BTreeMap<String, Box<RawValue>> =
        serde_json::from_slice(bytes).map_err(deserialization_error)?;
    read_metadata(bytes)?;
    let header = document
        .get("header")
        .ok_or_else(|| SaveStateError::CorruptedData("Missing save header".into()))?;
    let mut header: BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(header.get()).map_err(deserialization_error)?;
    let description = text.trim();
    if description.is_empty() {
        header.remove("description");
    } else {
        header.insert(
            "description".into(),
            to_raw_value(description).map_err(serialization_error)?,
        );
    }
    document.insert(
        "header".into(),
        to_raw_value(&header).map_err(serialization_error)?,
    );
    serde_json::to_vec(&document).map_err(serialization_error)
}

type FileMemory = PhysicalMemory<
    Bytes<CHIP_RAM_SIZE_512K>,
    Optional<Bytes<SLOW_RAM_SIZE>>,
    Optional<Bytes<MAX_FAST_RAM_SIZE>>,
    Required<RomReference>,
>;
type FileDisplay = Denise<FrameBuilder<Pixels>>;
type FileMachine = A500State<FileMemory, FileDisplay, SavedFloppy>;

/// File metadata and guest state, restored with a matching ROM and prepared disks.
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
    /// Captures a preview and current guest state using validated source metadata.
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

    pub fn video_standard(&self) -> VideoStandard {
        self.state.config.video_standard()
    }

    pub fn cpu(&self) -> &machine_loop::cpu::CpuState {
        &self.state.cpu
    }

    pub fn game_ports(&self) -> &machine_loop::game_ports::GamePorts {
        &self.state.game_ports
    }

    pub fn rom_identity(&self) -> (&str, Option<&str>) {
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        (rom.digest(), rom.name())
    }

    pub fn synthetic_rom(&self) -> bool {
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        rom.is_synthetic()
    }

    pub fn rom_matches(&self, bytes: &[u8]) -> bool {
        let (_, _, _, Required(rom)) = self.state.physical_memory.storage();
        rom.matches(bytes)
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

fn serialization_error(error: serde_json::Error) -> SaveStateError {
    SaveStateError::SerializationFailed(error.to_string())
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
