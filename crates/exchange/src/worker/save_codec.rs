//! Convert dispatched protocol values to and from the machine save codec.

use crate::machine_config::DeviceKind;
use crate::media::{MachineSetup, SourceImage};
use crate::save_metadata::{SaveAssociation, SaveDocumentReply, SaveDocumentRequest, SaveMetadata};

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
    pub(in crate::worker) fn into_core(self) -> save_state::machine::MachineSetup {
        save_state::machine::MachineSetup {
            config: self.config.into_core(),
            ports: self.ports.map(DeviceKind::into_core),
            drives: self.drives,
            rom: self.rom,
            disks: self.disks,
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
