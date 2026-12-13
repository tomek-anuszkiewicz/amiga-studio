//! Decode magnetic transitions and locate bits in a packed raw revolution.

use super::mfm::{decode_amiga_sector, MFM_SYNC_WORD, PREAMBLE_BYTES, RAW_MFM_SECTOR_BYTES};
use super::{SECTORS_PER_TRACK, SECTOR_DATA_BYTES};

const BIT_FIRST_RAW_IN_BYTE: u8 = 0x80;

/// Recover each run of zeros from the time between consecutive pulses,
/// including the pair on opposite sides of INDEX.
fn recover_bits(
    mut pulses: impl Iterator<Item = u64>,
    circumference: u64,
    cell_width: u64,
    bit_count: u32,
) -> Vec<bool> {
    let Some(first) = pulses.next() else {
        return Vec::new();
    };
    let mut pulse = first;
    let mut bits = Vec::with_capacity(bit_count as usize);
    for next in pulses.chain(std::iter::once(first + circumference)) {
        let gap = next - pulse;
        let cells = ((gap + cell_width / 2) / cell_width).max(1);
        bits.push(true);
        bits.extend(std::iter::repeat_n(false, (cells - 1) as usize));
        pulse = next;
    }
    bits
}

pub fn sectors_on_track(
    pulses: impl Iterator<Item = u64>,
    surface: u8,
    circumference: u64,
    cell_width: u64,
    bit_count: u32,
) -> Vec<(usize, [u8; SECTOR_DATA_BYTES])> {
    const SYNC_PAIR: u32 = ((MFM_SYNC_WORD as u32) << 16) | MFM_SYNC_WORD as u32;
    const SECTOR_FROM_SYNC: usize = RAW_MFM_SECTOR_BYTES - PREAMBLE_BYTES;
    let bits = recover_bits(pulses, circumference, cell_width, bit_count);
    if bits.len() < SECTOR_FROM_SYNC * 8 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut window = 0u32;
    // Each possible sync start, including those crossing the end of this turn.
    for i in 0..bits.len() + 31 {
        window = (window << 1) | u32::from(bits[i % bits.len()]);
        if i < 31 || window != SYNC_PAIR {
            continue;
        }
        let sync = i - 31;
        let mut bytes = [0; SECTOR_FROM_SYNC];
        for (byte, out) in bytes.iter_mut().enumerate() {
            for bit in 0..8 {
                *out = (*out << 1) | u8::from(bits[(sync + byte * 8 + bit) % bits.len()]);
            }
        }
        if let Ok((track, number, data)) = decode_amiga_sector(&bytes) {
            if track == surface && usize::from(number) < SECTORS_PER_TRACK {
                result.push((usize::from(number), data));
            }
        }
    }
    result
}

pub fn sector_occurrences(numbers: impl Iterator<Item = usize>) -> [usize; SECTORS_PER_TRACK] {
    let mut counts = [0; SECTORS_PER_TRACK];
    for number in numbers {
        counts[number] += 1;
    }
    counts
}

pub fn raw_bit_at(tick: u32, lap: u32, bits: u32) -> u32 {
    let boundary = (u64::from(tick) * u64::from(bits) + u64::from(lap / 2)) / u64::from(lap);
    (boundary as u32 + bits - 1) % bits
}

pub fn raw_bit_location(bit: u32) -> (usize, u8) {
    (
        (bit / u8::BITS) as usize,
        BIT_FIRST_RAW_IN_BYTE >> (bit % u8::BITS),
    )
}
