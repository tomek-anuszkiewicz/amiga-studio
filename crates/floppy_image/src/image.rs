//! Recognize a disk container before parsing its tracks.

use super::adf::{self, encode_sector_bytes, SECTOR_TRACK_BYTES};
use super::track::PreparedTrack;
use super::{extended_adf, MAX_ADF_BYTES, TRACKS_PER_DISK};
use extended_adf::{Entry, EntryKind};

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

    pub(super) fn prepare_track(
        &self,
        surface: usize,
        bytes: &[u8],
        bit_count: u32,
    ) -> PreparedTrack {
        match self {
            Self::Ordinary => {
                let start = surface * SECTOR_TRACK_BYTES;
                let data = &bytes[start..start + SECTOR_TRACK_BYTES];
                PreparedTrack::Sector {
                    packed_bits: encode_sector_bytes(surface as u8, data, bit_count),
                }
            }
            Self::Extended(entries) => entries.get(surface).map_or(PreparedTrack::Empty, |entry| {
                entry.prepare(surface, bytes, bit_count)
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Format {
    Ordinary,
    Extended(Box<[EntryKind]>),
}

impl Image {
    pub(super) fn format(&self) -> Format {
        match self {
            Self::Ordinary => Format::Ordinary,
            Self::Extended(entries) => Format::Extended(
                entries
                    .iter()
                    .take(TRACKS_PER_DISK)
                    .map(Entry::kind)
                    .collect(),
            ),
        }
    }
}
