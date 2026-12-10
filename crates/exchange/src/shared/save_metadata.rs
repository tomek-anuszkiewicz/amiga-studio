//! Detached metadata from a Player save document.

use crate::machine_config::FLOPPY_DRIVE_COUNT;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveAssociation {
    pub game_id: Option<String>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveMetadata {
    pub timestamp: u64,
    pub screenshot_png: Vec<u8>,
    pub association: SaveAssociation,
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    pub description: Option<String>,
}

#[derive(Debug)]
pub enum SaveDocumentRequest {
    Inspect(Vec<u8>),
    ReplaceDescription {
        document: Vec<u8>,
        description: String,
    },
}

#[derive(Debug)]
pub enum SaveDocumentReply {
    Metadata(SaveMetadata),
    Document(Vec<u8>),
}
