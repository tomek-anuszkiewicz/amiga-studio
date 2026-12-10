//! Detached metadata from a Player save document.

use crate::machine_config::FLOPPY_DRIVE_COUNT;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveAssociation {
    pub game_id: Option<String>,
    pub mounted: [Option<String>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveStateHeader {
    pub timestamp: u64,
    #[serde(with = "preview")]
    pub screenshot_png: Vec<u8>,
    pub association: SaveAssociation,
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

mod preview {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{de, Deserializer, Serializer};
    use std::fmt;

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], encoder: S) -> Result<S::Ok, S::Error> {
        encoder.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(decoder: D) -> Result<Vec<u8>, D::Error> {
        struct Preview;

        impl de::Visitor<'_> for Preview {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a canonical Base64 string")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Vec<u8>, E> {
                STANDARD.decode(text).map_err(E::custom)
            }
        }

        decoder.deserialize_str(Preview)
    }
}
