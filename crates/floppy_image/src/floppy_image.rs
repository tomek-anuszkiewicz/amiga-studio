//! Structure and update rules for ordinary DD ADF and single-revolution UAE-1ADF.

mod layout;
mod magnetic;
pub mod mfm;

use config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use floppy::{
    nominal_turn_cck, FloppyDisk, FloppyDrive, Track, RAW_CELL_HZ, TRACKS_PER_DISK, TRACK_BITS,
};
use layout::{
    encode_sector_bytes, raw_collision, write_raw_track, Format, Image, SECTOR_TRACK_BYTES,
};
use magnetic::{raw_bit_at, raw_bit_location, sector_occurrences, sectors_on_track};
use std::borrow::Borrow;

pub const SECTORS_PER_TRACK: usize = 11;
pub const SECTOR_DATA_BYTES: usize = 512;
pub const FORMATTED_DISK_BYTES: usize = TRACKS_PER_DISK * SECTORS_PER_TRACK * SECTOR_DATA_BYTES; // 901,120 bytes (880 KB)

pub const MAX_ADF_BYTES: usize = 32 * 1024 * 1024;

/// Check the complete container without expanding its magnetic surfaces.
pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    Image::parse(bytes).map(|_| ())
}

/// Projection grid of the mounted source, retained even if its file changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskImageFormat(Format);

pub type DiskImageFormats = [Option<DiskImageFormat>; FLOPPY_DRIVE_COUNT];

impl DiskImageFormat {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Ok(Self(Image::parse(bytes)?.format()))
    }

    /// Apply a complete detached magnetic track to the current confirmed image.
    /// Returns whether any committed image bytes would change.
    /// Angular positions count nominal-speed CCKs from INDEX in ascending order.
    pub fn apply_track_snapshot(
        &self,
        bytes: &mut Vec<u8>,
        surface: usize,
        clock_hz: u32,
        impulse_positions: &[u32],
    ) -> Result<bool, String> {
        if surface >= TRACKS_PER_DISK {
            return Err("The recorded surface is outside the disk geometry".into());
        }
        if ![VideoStandard::Pal, VideoStandard::Ntsc]
            .into_iter()
            .any(|standard| standard.color_clock_hz() == clock_hz)
        {
            return Err("Unsupported clock frequency for a magnetic track snapshot".into());
        }
        let lap = nominal_turn_cck(clock_hz);
        if impulse_positions.last().is_some_and(|&tick| tick >= lap)
            || impulse_positions.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err("Expected increasing magnetic positions within one turn".into());
        }
        match (&self.0, Image::parse(bytes)?) {
            (Format::Ordinary, Image::Ordinary) => {
                let mut changed = false;
                for (number, data) in complete_sectors(impulse_positions, surface as u8, clock_hz) {
                    let offset = (surface * SECTORS_PER_TRACK + number) * SECTOR_DATA_BYTES;
                    let payload = &mut bytes[offset..offset + SECTOR_DATA_BYTES];
                    if *payload != data[..] {
                        payload.copy_from_slice(&data);
                        changed = true;
                    }
                }
                Ok(changed)
            }
            (Format::Extended(grids), Image::Extended(entries)) => {
                let entry = entries
                    .get(surface)
                    .ok_or("The current UAE-1ADF has no descriptor for the recorded surface")?;
                let (count, current) = entry.grid(surface, bytes);
                if count != grids.get(surface).copied().unwrap_or(TRACK_BITS) {
                    return Err(
                        "The current UAE-1ADF raw track length changed during recording".into(),
                    );
                }
                let mut payload = complete_raw_bits(impulse_positions, lap, count)
                    .map_err(|bit| raw_collision(surface, bit))?;
                if count % 8 != 0 {
                    let end = payload.len() - 1;
                    // The unused low bits of the final byte are file padding.
                    payload[end] |= current[end] & (u8::MAX >> (count % 8));
                }
                if payload == current {
                    return Ok(false);
                }
                write_raw_track(bytes, entry, surface, count, &payload).map(|()| true)
            }
            _ => Err("The bound disk image format changed during recording".into()),
        }
    }
}

impl Image {
    fn prepare(&self, bytes: &[u8]) -> Result<FloppyDisk, String> {
        let tracks = match self {
            Self::Ordinary => bytes
                .chunks_exact(SECTOR_TRACK_BYTES)
                .enumerate()
                .map(|(track, source)| {
                    Track::from_nominal_cells(&encode_sector_bytes(track as u8, source))
                })
                .collect::<Result<_, _>>()?,
            Self::Extended(entries) => (0..TRACKS_PER_DISK)
                .map(|index| {
                    let (bits, raw) = entries.get(index).map_or_else(
                        || (TRACK_BITS, vec![0; (TRACK_BITS / 8) as usize]),
                        |entry| entry.grid(index, bytes),
                    );
                    Track::from_packed_revolution(bits, raw)
                })
                .collect::<Result<_, _>>()?,
        };
        FloppyDisk::from_tracks(tracks)
    }
}

/// Validate the complete source before preparing any surface for the drive.
pub fn prepare_adf(bytes: &[u8]) -> Result<FloppyDisk, String> {
    Image::parse(bytes)?.prepare(bytes)
}

/// Prepare all tracks and the write-back format from the same validated image.
pub fn prepare_with_format(bytes: &[u8]) -> Result<(FloppyDisk, DiskImageFormat), String> {
    let image = Image::parse(bytes)?;
    Ok((image.prepare(bytes)?, DiskImageFormat(image.format())))
}

/// Compare a live or saved drive, including its written tracks, with a source image.
pub fn tracks_match_adf<Tracks: Borrow<Option<Vec<Track>>>>(
    drive: &FloppyDrive<Tracks>,
    bytes: &[u8],
) -> Option<bool> {
    Some(drive.tracks().borrow().as_ref() == Some(&prepare_adf(bytes).ok()?.into_tracks()))
}

fn complete_sectors(
    positions: &[u32],
    surface: u8,
    clock_hz: u32,
) -> impl Iterator<Item = (usize, [u8; SECTOR_DATA_BYTES])> {
    let cell_width = u64::from(clock_hz);
    let sample_width = u64::from(RAW_CELL_HZ);
    let pulses: Vec<_> = positions
        .iter()
        .map(|&tick| {
            let angle = u64::from(tick) * sample_width;
            // The first CCK at a nominal boundary samples the boundary itself.
            // Use the same nominal slot angles as the drive's packed track.
            angle - (angle % cell_width) % sample_width
        })
        .collect();
    let sectors = sectors_on_track(&pulses, surface, clock_hz, |number, data, _, _| {
        (number, data)
    });
    let counts = sector_occurrences(sectors.iter().map(|(number, _)| *number));
    sectors
        .into_iter()
        .filter(move |(number, _)| counts[*number] == 1)
}

fn complete_raw_bits(positions: &[u32], lap: u32, bits: u32) -> Result<Vec<u8>, u32> {
    let mut payload = vec![0; bits.div_ceil(8) as usize];
    let mut conflict = None;
    for &tick in positions {
        let bit = raw_bit_at(tick, lap, bits);
        let (byte, flag) = raw_bit_location(bit);
        let byte = &mut payload[byte];
        if *byte & flag != 0 {
            conflict = Some(conflict.map_or(bit, |earlier: u32| earlier.min(bit)));
        }
        *byte |= flag;
    }
    conflict.map_or(Ok(payload), Err)
}
