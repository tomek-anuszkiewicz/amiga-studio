//! Structure and update rules for ordinary DD ADF and single-revolution UAE-1ADF.

mod adf;
mod extended_adf;
mod image;
mod magnetic;
pub mod mfm;
mod track;

use adf::complete_sectors;
use extended_adf::{project_raw_bits, raw_collision, write_raw_track, EntryKind};
use image::{Format, Image};
use track::SevenCckGrid;

pub use config::VideoStandard;
pub use track::{PreparedTrack, RecordedTrack};

const TRACKS_PER_DISK: usize = 160;
pub const SECTORS_PER_TRACK: usize = 11;
pub const SECTOR_DATA_BYTES: usize = 512;
pub const FORMATTED_DISK_BYTES: usize = TRACKS_PER_DISK * SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
pub const MAX_ADF_BYTES: usize = 32 * 1024 * 1024;

/// Check the complete container without expanding its magnetic surfaces.
pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    Image::parse(bytes).map(|_| ())
}

/// The format and descriptor geometry of the original mounted image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskImageFormat(Format);

impl DiskImageFormat {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Ok(Self(Image::parse(bytes)?.format()))
    }

    /// Apply a complete detached recording to the latest confirmed image.
    /// Returns whether any image bytes would change.
    pub fn apply_recorded_track(
        &self,
        bytes: &mut Vec<u8>,
        surface: usize,
        recording: RecordedTrack<'_>,
    ) -> Result<bool, String> {
        if surface >= TRACKS_PER_DISK {
            return Err("The recorded surface is outside the disk geometry".into());
        }
        let grid = SevenCckGrid::new(recording.standard);
        grid.validate(recording)?;
        match (&self.0, Image::parse(bytes)?) {
            (Format::Ordinary, Image::Ordinary) => Ok(apply_sector_payloads(
                bytes,
                surface,
                complete_sectors(
                    grid.impulses(recording),
                    surface as u8,
                    grid.turn_cck,
                    grid.bit_count,
                ),
            )),
            (Format::Extended(original), Image::Extended(entries)) => {
                let entry = entries
                    .get(surface)
                    .ok_or("The current UAE-1ADF has no descriptor for the recorded surface")?;
                let normalized = EntryKind::Raw(grid.bit_count);
                let current_kind = entry.kind();
                let mounted_kind = original.get(surface).copied().unwrap_or(EntryKind::Raw(0));
                if current_kind != mounted_kind && current_kind != normalized {
                    return Err(
                        "The current UAE-1ADF raw track length changed during recording".into(),
                    );
                }
                let mut payload = project_raw_bits(
                    recording.packed_bits,
                    recording.exceptional_positions,
                    grid.turn_cck,
                    grid.bit_count,
                )
                .map_err(|bit| raw_collision(surface, bit))?;
                let current = entry.data(bytes);
                let tail = grid.bit_count % u8::BITS;
                let last = payload.len() - 1;
                if tail != 0 {
                    if let Some(&old) = current.get(last) {
                        payload[last] |= old & (u8::MAX >> tail);
                    }
                }
                if current_kind == normalized && current.starts_with(&payload) {
                    return Ok(false);
                }
                write_raw_track(bytes, entry, surface, grid.bit_count, &payload).map(|()| true)
            }
            _ => Err("The bound disk image format changed during recording".into()),
        }
    }
}

fn apply_sector_payloads(
    bytes: &mut [u8],
    surface: usize,
    sectors: impl Iterator<Item = (usize, [u8; SECTOR_DATA_BYTES])>,
) -> bool {
    let mut changed = false;
    for (number, data) in sectors {
        let offset = (surface * SECTORS_PER_TRACK + number) * SECTOR_DATA_BYTES;
        let payload = &mut bytes[offset..offset + SECTOR_DATA_BYTES];
        if *payload != data[..] {
            payload.copy_from_slice(&data);
            changed = true;
        }
    }
    changed
}

impl Image {
    fn prepare_tracks(&self, bytes: &[u8], standard: VideoStandard) -> Vec<PreparedTrack> {
        let count = SevenCckGrid::new(standard).bit_count;
        (0..TRACKS_PER_DISK)
            .map(|surface| self.prepare_track(surface, bytes, count))
            .collect()
    }
}

/// Validate the complete source before preparing any surface for insertion.
pub fn prepare_tracks(bytes: &[u8], standard: VideoStandard) -> Result<Vec<PreparedTrack>, String> {
    Ok(Image::parse(bytes)?.prepare_tracks(bytes, standard))
}

/// Prepare the surfaces and bind the write-back format from the same source.
pub fn prepare_tracks_with_format(
    bytes: &[u8],
    standard: VideoStandard,
) -> Result<(Vec<PreparedTrack>, DiskImageFormat), String> {
    let image = Image::parse(bytes)?;
    Ok((
        image.prepare_tracks(bytes, standard),
        DiskImageFormat(image.format()),
    ))
}

/// Compare packed bits and timing against a completely validated source.
/// A live track with exceptional pulses cannot match prepared source media.
pub fn prepared_tracks_match_adf(
    tracks: &[PreparedTrack],
    bytes: &[u8],
    standard: VideoStandard,
) -> Result<bool, String> {
    let image = Image::parse(bytes)?;
    let count = SevenCckGrid::new(standard).bit_count;
    Ok(tracks.len() == TRACKS_PER_DISK
        && tracks.iter().enumerate().all(|(surface, track)| {
            track.matches(&image.prepare_track(surface, bytes, count), count)
        }))
}
