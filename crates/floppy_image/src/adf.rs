//! Ordinary DD ADF sector representation and track encoding.

use super::magnetic::{sector_occurrences, sectors_on_track};
use super::track::clear_padding;
use super::{mfm, FORMATTED_DISK_BYTES, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};
use config::floppy_geometry::CELL_CCK;

pub const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;

pub fn validate_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() == FORMATTED_DISK_BYTES {
        Ok(())
    } else {
        Err(format!("Unsupported ADF length: {} bytes", bytes.len()))
    }
}

pub fn encode_sector_bytes(track: u8, source: &[u8], bit_count: u32) -> Vec<u8> {
    let mut destination = vec![mfm::MFM_GAP_BYTE; bit_count.div_ceil(u8::BITS) as usize];
    for (sector, payload) in source.chunks_exact(SECTOR_DATA_BYTES).enumerate() {
        let mut bytes = [0; SECTOR_DATA_BYTES];
        bytes.copy_from_slice(payload);
        let encoded = mfm::encode_amiga_sector(track, sector as u8, &bytes);
        let offset = sector * encoded.len();
        destination[offset..offset + encoded.len()].copy_from_slice(&encoded);
        if offset != 0 && destination[offset - 1] & mfm::BIT_MFM_DATA_LSB != 0 {
            destination[offset] &= !mfm::BIT_MFM_FIRST_CLOCK;
        }
    }
    let gap = source.len() / SECTOR_DATA_BYTES * mfm::RAW_MFM_SECTOR_BYTES;
    if destination[gap - 1] & mfm::BIT_MFM_DATA_LSB != 0 {
        destination[gap] &= !mfm::BIT_MFM_FIRST_CLOCK;
    }
    clear_padding(&mut destination, bit_count);
    destination
}

pub fn complete_sectors(
    positions: impl Iterator<Item = u32>,
    surface: u8,
    turn_cck: u32,
    bit_count: u32,
) -> impl Iterator<Item = (usize, [u8; SECTOR_DATA_BYTES])> {
    let sectors = sectors_on_track(
        positions.map(u64::from),
        surface,
        u64::from(turn_cck),
        u64::from(CELL_CCK),
        bit_count,
    );
    unique_sectors(sectors)
}

fn unique_sectors(
    sectors: Vec<(usize, [u8; SECTOR_DATA_BYTES])>,
) -> impl Iterator<Item = (usize, [u8; SECTOR_DATA_BYTES])> {
    let counts = sector_occurrences(sectors.iter().map(|(number, _)| *number));
    sectors
        .into_iter()
        .filter(move |(number, _)| counts[*number] == 1)
}
