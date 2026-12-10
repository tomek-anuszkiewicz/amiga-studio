//! Ordinary DD ADF sector representation and track encoding.

use super::magnetic::{sector_occurrences, sectors_on_track};
use super::{
    mfm, FORMATTED_DISK_BYTES, RAW_CELL_HZ, SECTORS_PER_TRACK, SECTOR_DATA_BYTES, TRACK_BITS,
};

pub const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;

pub fn validate_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() == FORMATTED_DISK_BYTES {
        Ok(())
    } else {
        Err(format!("Unsupported ADF length: {} bytes", bytes.len()))
    }
}

pub fn encode_sector_bytes(track: u8, source: &[u8]) -> Vec<u8> {
    let mut destination = vec![mfm::MFM_GAP_BYTE; (TRACK_BITS / 8) as usize];
    for (sector, payload) in source.chunks_exact(SECTOR_DATA_BYTES).enumerate() {
        let mut bytes = [0; SECTOR_DATA_BYTES];
        bytes.copy_from_slice(payload);
        let encoded = mfm::encode_amiga_sector(track, sector as u8, &bytes);
        let offset = sector * encoded.len();
        destination[offset..offset + encoded.len()].copy_from_slice(&encoded);
        // Correct the first clock of the following preamble/gap at the join.
        if encoded[encoded.len() - 1] & mfm::BIT_MFM_DATA_LSB != 0 {
            destination[offset + encoded.len()] &= !mfm::BIT_MFM_FIRST_CLOCK;
        }
        if offset != 0 && destination[offset - 1] & mfm::BIT_MFM_DATA_LSB != 0 {
            destination[offset] &= !mfm::BIT_MFM_FIRST_CLOCK;
        }
    }
    destination
}

pub fn complete_sectors(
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
