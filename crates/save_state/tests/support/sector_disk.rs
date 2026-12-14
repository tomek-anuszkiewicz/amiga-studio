//! Builds prepared media from the known zero-sector MFM fixture.

#![allow(dead_code)]

use config::VideoStandard;
use machine_loop::floppy::{FloppyDisk, Track};

const ZERO_SURFACE: &[u8; 12_500] =
    include_bytes!("../../../floppy/tests/fixtures/zero_sector_surface_0.bin");
pub const PAYLOAD_BYTES: usize = 512;
pub const SECTOR_BYTES: usize = 1_088;
pub const DISK_PAYLOAD_BYTES: usize = 160 * 11 * PAYLOAD_BYTES;

fn set_clocks(bytes: &mut [u8], mut previous_data: bool) {
    for byte in bytes {
        let mut clocked = *byte & 0x55;
        for data_bit in (0..8).step_by(2).rev() {
            let current_data = clocked & (1 << data_bit) != 0;
            if !previous_data && !current_data {
                clocked |= 1 << (data_bit + 1);
            }
            previous_data = current_data;
        }
        *byte = clocked;
    }
}

pub fn sector(surface: u8, number: usize, payload: &[u8], labeled: bool) -> [u8; SECTOR_BYTES] {
    let start = number * SECTOR_BYTES;
    let mut raw = [0; SECTOR_BYTES];
    raw.copy_from_slice(&ZERO_SURFACE[start..start + SECTOR_BYTES]);

    let odd_surface = (surface >> 1) & 0x55;
    let even_surface = surface & 0x55;
    raw[9] = odd_surface;
    raw[13] = even_surface;
    raw[53] = odd_surface ^ even_surface;
    if labeled {
        raw[19] ^= 1;
        raw[55] ^= 1;
    }

    let mut checksum = [0; 4];
    for (index, &byte) in payload.iter().enumerate() {
        let odd = (byte >> 1) & 0x55;
        let even = byte & 0x55;
        raw[64 + index] = odd;
        raw[576 + index] = even;
        checksum[index % 4] ^= odd ^ even;
    }
    raw[60..64].copy_from_slice(&checksum);
    set_clocks(&mut raw[8..], true);
    raw
}

pub fn tracks(standard: VideoStandard, payload: &[u8]) -> Vec<Track> {
    assert_eq!(payload.len(), DISK_PAYLOAD_BYTES);
    let clock = standard.color_clock_hz();
    let bit_count = clock / 5 / 7;
    payload
        .chunks_exact(11 * PAYLOAD_BYTES)
        .enumerate()
        .map(|(surface, sectors)| {
            let mut packed = Vec::with_capacity(bit_count.div_ceil(8) as usize);
            for (number, payload) in sectors.chunks_exact(PAYLOAD_BYTES).enumerate() {
                let mut encoded = sector(surface as u8, number, payload, false);
                if packed.last().is_some_and(|last| last & 1 != 0) {
                    encoded[0] &= 0x7f;
                }
                packed.extend_from_slice(&encoded);
            }
            let gap = packed.len();
            let previous_data = packed[gap - 1] & 1 != 0;
            packed.resize(bit_count.div_ceil(8) as usize, 0xaa);
            if previous_data {
                packed[gap] &= 0x7f;
            }
            if bit_count % 8 != 0 {
                let last = packed.len() - 1;
                packed[last] &= 0xff << (8 - bit_count % 8);
            }
            Track::from_seven_cck_cells(clock, packed).unwrap()
        })
        .collect()
}

pub fn disk(standard: VideoStandard, payload: &[u8]) -> FloppyDisk {
    FloppyDisk::from_tracks(tracks(standard, payload)).unwrap()
}

fn checksum(bytes: &[u8]) -> [u8; 4] {
    let mut result = [0; 4];
    for (index, byte) in bytes.iter().enumerate() {
        result[index % 4] ^= byte & 0x55;
    }
    result
}

fn decoded_byte(odd: u8, even: u8) -> u8 {
    ((odd & 0x55) << 1) | (even & 0x55)
}

fn decode_sector(bytes: &[u8; SECTOR_BYTES - 8], surface: u8) -> Option<(usize, [u8; 512])> {
    let header = std::array::from_fn(|index| decoded_byte(bytes[index], bytes[index + 4]));
    let [format, track, number, remaining] = header;
    if format != 0xff || track != surface || number >= 11 || remaining != 11 - number {
        return None;
    }
    let header_sum =
        std::array::from_fn(|index| decoded_byte(bytes[index + 40], bytes[index + 44]));
    let data_sum = std::array::from_fn(|index| decoded_byte(bytes[index + 48], bytes[index + 52]));
    if checksum(&bytes[..40]) != header_sum || checksum(&bytes[56..]) != data_sum {
        return None;
    }
    let payload = std::array::from_fn(|index| decoded_byte(bytes[56 + index], bytes[568 + index]));
    Some((usize::from(number), payload))
}

/// Observe complete fast-cell sectors using the track's physical transitions.
pub fn payloads(track: &Track, clock_hz: u32, surface: u8) -> [Option<[u8; 512]>; 11] {
    payloads_from_pulses(clock_hz, surface, |tick| track.pulse_at(tick, clock_hz))
}

pub fn payloads_from_pulses(
    clock_hz: u32,
    surface: u8,
    pulse_at: impl Fn(u32) -> bool,
) -> [Option<[u8; 512]>; 11] {
    let turn = clock_hz / 5;
    let mut sectors = [None; 11];
    let mut duplicate = [false; 11];
    let pulses: Vec<_> = (0..turn).map(pulse_at).collect();
    let pulse = |tick: u32| pulses[(tick % turn) as usize];
    let mut sync = [0u32; 7];
    for tick in 0..turn {
        let word = &mut sync[(tick % 7) as usize];
        *word = (*word << 1) | u32::from(pulse(tick));
        if *word != 0x4489_4489 {
            continue;
        }
        let body = std::array::from_fn(|index| {
            (0..8).fold(0, |byte, bit| {
                (byte << 1) | u8::from(pulse(tick + (index as u32 * 8 + bit + 1) * 7))
            })
        });
        if let Some((number, payload)) = decode_sector(&body, surface) {
            duplicate[number] |= sectors[number].replace(payload).is_some();
        }
    }
    std::array::from_fn(|number| sectors[number].filter(|_| !duplicate[number]))
}
