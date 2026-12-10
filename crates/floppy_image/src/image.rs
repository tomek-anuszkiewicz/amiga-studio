//! Recognize a disk container before parsing its tracks.

use super::{adf, extended_adf, MAX_ADF_BYTES, TRACKS_PER_DISK};
use extended_adf::Entry;

pub enum Image {
    Ordinary,
    Extended(Vec<Entry>),
}

impl Image {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(b"UAE--ADF") {
            return Err("Unsupported older UAE--ADF format".into());
        }
        if bytes.len() > MAX_ADF_BYTES {
            return Err("ADF exceeds the 32 MiB input limit".into());
        }
        if bytes.starts_with(b"UAE-1ADF") {
            return extended_adf::parse(bytes).map(Self::Extended);
        }
        adf::validate_size(bytes)?;
        Ok(Self::Ordinary)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    Ordinary,
    Extended(Box<[u32]>),
}

impl Image {
    pub(super) fn format(&self) -> Format {
        match self {
            Self::Ordinary => Format::Ordinary,
            Self::Extended(entries) => Format::Extended(
                entries
                    .iter()
                    .take(TRACKS_PER_DISK)
                    .map(Entry::bit_count)
                    .collect(),
            ),
        }
    }
}
