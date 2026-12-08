//! Save-file metadata and validation for bytes already selected by the host.

use crate::machine_config::FLOPPY_DRIVE_COUNT;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveAssociation {
    pub game_id: Option<String>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
}

impl SaveAssociation {
    pub(crate) fn from_core(association: save_state::SaveAssociation) -> Self {
        Self {
            game_id: association.game_id,
            mounted: association.mounted,
        }
    }

    pub(crate) fn into_core(self) -> save_state::SaveAssociation {
        save_state::SaveAssociation {
            game_id: self.game_id,
            mounted: self.mounted,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveStateHeader {
    pub timestamp: u64,
    pub screenshot_png: Vec<u8>,
    pub association: SaveAssociation,
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    pub description: Option<String>,
}

impl SaveStateHeader {
    pub(crate) fn from_core(header: save_state::SaveStateHeader) -> Self {
        Self {
            timestamp: header.timestamp,
            screenshot_png: header.screenshot_png,
            association: SaveAssociation::from_core(header.association),
            read_only: header.read_only,
            description: header.description,
        }
    }

    #[cfg(all(
        not(target_arch = "wasm32"),
        any(test, feature = "native-test-observation")
    ))]
    pub(crate) fn into_core(self) -> save_state::SaveStateHeader {
        save_state::SaveStateHeader {
            timestamp: self.timestamp,
            screenshot_png: self.screenshot_png,
            association: self.association.into_core(),
            read_only: self.read_only,
            description: self.description,
        }
    }
}

pub fn read_save_header(bytes: &[u8]) -> Result<SaveStateHeader, String> {
    let header = save_state::SaveState::from_bytes(bytes)
        .map_err(|error| error.to_string())?
        .header;
    Ok(SaveStateHeader::from_core(header))
}

/// Decodes the selected save's preview without loading the guest state.
pub fn read_save_preview(bytes: &[u8]) -> Result<Vec<u8>, String> {
    #[derive(Deserialize)]
    struct Preview {
        header: save_state::SaveStateHeader,
    }

    serde_json::from_slice::<Preview>(bytes)
        .map(|saved| saved.header.screenshot_png)
        .map_err(|error| error.to_string())
}

/// Rewrites only the header of a save whose association the host has checked.
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_save_description(bytes: &[u8], text: &str) -> Result<Vec<u8>, String> {
    use serde_json::value::{to_raw_value, RawValue};
    use std::collections::BTreeMap;

    let mut document: BTreeMap<String, Box<RawValue>> =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let header = document.get("header").ok_or("Missing save header")?;
    let mut header: save_state::SaveStateHeader =
        serde_json::from_str(header.get()).map_err(|error| error.to_string())?;
    let description = text.trim();
    header.description = (!description.is_empty()).then(|| description.to_owned());
    document.insert(
        "header".into(),
        to_raw_value(&header).map_err(|error| error.to_string())?,
    );
    serde_json::to_vec(&document).map_err(|error| error.to_string())
}
