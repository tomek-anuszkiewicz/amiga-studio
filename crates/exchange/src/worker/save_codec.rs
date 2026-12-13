//! Convert dispatched protocol values to and from the machine save codec.

use crate::machine_config::DeviceKind;
use crate::media::{MachineSetup, PreparedDisk, PreparedTrack, SourceImage};
use crate::save_metadata::{SaveAssociation, SaveDocumentReply, SaveDocumentRequest, SaveMetadata};
use machine_loop::floppy::Track;

pub fn edit_save_document(request: SaveDocumentRequest) -> Result<SaveDocumentReply, String> {
    match request {
        SaveDocumentRequest::Inspect(document) => save_state::read_metadata(&document)
            .map(|metadata| SaveDocumentReply::Metadata(SaveMetadata::from_core(metadata))),
        SaveDocumentRequest::ReplaceDescription {
            document,
            description,
        } => save_state::replace_description(&document, &description)
            .map(SaveDocumentReply::Document),
    }
    .map_err(|error| error.to_string())
}

impl DeviceKind {
    pub(in crate::worker) fn into_core(self) -> save_state::machine::DeviceKind {
        match self {
            Self::Disconnected => save_state::machine::DeviceKind::Disconnected,
            Self::Mouse => save_state::machine::DeviceKind::Mouse,
            Self::Joystick => save_state::machine::DeviceKind::Joystick,
        }
    }

    pub(in crate::worker) fn from_core(device: save_state::machine::DeviceKind) -> Self {
        match device {
            save_state::machine::DeviceKind::Disconnected => Self::Disconnected,
            save_state::machine::DeviceKind::Mouse => Self::Mouse,
            save_state::machine::DeviceKind::Joystick => Self::Joystick,
        }
    }
}
impl SourceImage {
    pub(in crate::worker) fn into_core(self) -> save_state::SourceImage {
        save_state::SourceImage {
            name: self.name,
            bytes: self.bytes,
        }
    }
}

impl MachineSetup {
    pub(in crate::worker) fn into_core(self) -> Result<save_state::machine::MachineSetup, String> {
        let mut disks: [Option<save_state::machine::PreparedDisk>;
            crate::machine_config::FLOPPY_DRIVE_COUNT] = Default::default();
        for (drive, (disk, prepared)) in self.disks.into_iter().zip(&mut disks).enumerate() {
            *prepared = disk
                .map(PreparedDisk::into_core)
                .transpose()
                .map_err(|error| format!("Disk for DF{drive}: {error}"))?;
        }
        Ok(save_state::machine::MachineSetup {
            config: self.config.into_core(),
            ports: self.ports.map(DeviceKind::into_core),
            drives: self.drives,
            rom: self.rom,
            disks,
        })
    }
}

impl PreparedDisk {
    pub(in crate::worker) fn into_core(self) -> Result<save_state::machine::PreparedDisk, String> {
        let tracks = self
            .tracks
            .into_iter()
            .map(PreparedTrack::into_core)
            .collect::<Result<_, _>>()?;
        save_state::machine::PreparedDisk::from_tracks(tracks, self.name)
    }
}

impl PreparedTrack {
    pub(in crate::worker) fn into_core(self) -> Result<Track, String> {
        match self {
            Self::Empty => Ok(Track::silent()),
            Self::Sector {
                clock_hz,
                packed_bits,
            } => Track::from_seven_cck_cells(clock_hz, packed_bits),
            Self::Raw {
                bit_count,
                packed_bits,
            } => Track::from_packed_revolution(bit_count, packed_bits),
        }
    }
}
impl SaveAssociation {
    pub(in crate::worker) fn from_core(association: save_state::SaveAssociation) -> Self {
        Self {
            game_id: association.game_id,
            mounted: association.mounted,
        }
    }

    pub(in crate::worker) fn into_core(self) -> save_state::SaveAssociation {
        save_state::SaveAssociation {
            game_id: self.game_id,
            mounted: self.mounted,
        }
    }
}

impl SaveMetadata {
    pub(in crate::worker) fn from_core(header: save_state::SaveStateHeader) -> Self {
        Self {
            timestamp: header.timestamp,
            screenshot_png: header.screenshot_png,
            association: SaveAssociation::from_core(header.association),
            read_only: header.read_only,
            description: header.description,
        }
    }
}
