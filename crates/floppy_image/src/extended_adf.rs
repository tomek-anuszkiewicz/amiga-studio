//! Single-revolution Extended ADF descriptors, track preparation and write-back.

use super::adf::{encode_sector_bytes, SECTOR_TRACK_BYTES};
use super::magnetic::{raw_bit_at, raw_bit_location};
use super::track::{clear_padding, PreparedTrack};
use super::MAX_ADF_BYTES;
use std::ops::Range;

const HEADER_BYTES: usize = 12;
const DESCRIPTOR_BYTES: usize = 12;
const TRACK_COUNT_OFFSET: usize = 10;
const REVOLUTION_COUNT_OFFSET: usize = 2;
const TRACK_TYPE_OFFSET: usize = 3;
const ALLOCATED_BYTES_RANGE: Range<usize> = 4..8;
const USED_BITS_RANGE: Range<usize> = 8..12;
const SINGLE_REVOLUTION_CODE: u8 = 0;
const SECTOR_TRACK_TYPE: u8 = 0;
const RAW_TRACK_TYPE: u8 = 1;
// WinUAE treats tracks over 20,000 bytes as high density.
const MAX_DD_BYTES: usize = 20_000;
const MAX_DD_BITS: u32 = (MAX_DD_BYTES * 8) as u32;

pub struct Entry {
    kind: EntryKind,
    data: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Sector,
    Raw(u32),
}

pub fn parse(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let header = bytes
        .get(..HEADER_BYTES)
        .ok_or("Truncated UAE-1ADF header")?;
    let count = usize::from(u16::from_be_bytes(std::array::from_fn(|byte| {
        header[TRACK_COUNT_OFFSET + byte]
    })));
    if count == 0 {
        return Err("UAE-1ADF declares no tracks".into());
    }
    let mut offset = HEADER_BYTES + count * DESCRIPTOR_BYTES;
    let table = bytes
        .get(HEADER_BYTES..offset)
        .ok_or("Truncated UAE-1ADF descriptor table")?;
    let mut entries = Vec::with_capacity(count);
    for (index, descriptor) in table.chunks_exact(DESCRIPTOR_BYTES).enumerate() {
        let invalid = |reason: &str| format!("UAE-1ADF track {index}: {reason}");
        if descriptor[REVOLUTION_COUNT_OFFSET] != SINGLE_REVOLUTION_CODE {
            return Err(invalid("multiple revolutions are unsupported"));
        }
        let normal = match descriptor[TRACK_TYPE_OFFSET] {
            SECTOR_TRACK_TYPE => true,
            RAW_TRACK_TYPE => false,
            _ => return Err(invalid("unsupported track type")),
        };
        let allocation = u32::from_be_bytes(std::array::from_fn(|byte| {
            descriptor[ALLOCATED_BYTES_RANGE.start + byte]
        })) as usize;
        let bits = u32::from_be_bytes(std::array::from_fn(|byte| {
            descriptor[USED_BITS_RANGE.start + byte]
        }));
        if allocation % 2 != 0 {
            return Err(invalid("odd track allocation"));
        }
        let end = offset
            .checked_add(allocation)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| invalid("truncated track allocation"))?;
        if bits.div_ceil(8) as usize > allocation {
            return Err(invalid("used bit count exceeds allocation"));
        }
        if normal
            && (allocation < SECTOR_TRACK_BYTES
                || (bits != 0 && bits != (SECTOR_TRACK_BYTES * 8) as u32))
        {
            return Err(invalid("expected eleven 512-byte AmigaDOS sectors"));
        }
        if !normal && bits > MAX_DD_BITS {
            return Err(invalid("raw track exceeds supported DD density"));
        }
        entries.push(Entry {
            kind: if normal {
                EntryKind::Sector
            } else {
                EntryKind::Raw(bits)
            },
            data: offset..end,
        });
        offset = end;
    }
    if offset != bytes.len() {
        return Err("Unexpected data after the last UAE-1ADF track allocation".into());
    }
    Ok(entries)
}

impl Entry {
    pub(super) fn kind(&self) -> EntryKind {
        self.kind
    }

    pub(super) fn data<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.data.clone()]
    }

    pub(super) fn prepare(&self, surface: usize, bytes: &[u8], sector_bits: u32) -> PreparedTrack {
        let data = self.data(bytes);
        match self.kind {
            EntryKind::Sector => PreparedTrack::Sector {
                packed_bits: encode_sector_bytes(
                    surface as u8,
                    &data[..SECTOR_TRACK_BYTES],
                    sector_bits,
                ),
            },
            EntryKind::Raw(0) => PreparedTrack::Empty,
            EntryKind::Raw(bit_count) => {
                let mut packed_bits = data[..bit_count.div_ceil(u8::BITS) as usize].to_vec();
                clear_padding(&mut packed_bits, bit_count);
                PreparedTrack::Raw {
                    bit_count,
                    packed_bits,
                }
            }
        }
    }
}

pub fn raw_collision(surface: usize, bit: u32) -> String {
    format!(
        "UAE-1ADF track {surface}, bit {bit}: two magnetic transitions cannot fit in one raw bit"
    )
}

pub fn write_raw_track(
    bytes: &mut Vec<u8>,
    entry: &Entry,
    surface: usize,
    count: u32,
    payload: &[u8],
) -> Result<(), String> {
    let allocation = entry.data.len().max(payload.len().next_multiple_of(2));
    let growth = allocation - entry.data.len();
    if bytes.len() + growth > MAX_ADF_BYTES {
        return Err("The recorded UAE-1ADF would exceed the 32 MiB limit".into());
    }
    if growth != 0 {
        bytes.splice(
            entry.data.end..entry.data.end,
            std::iter::repeat_n(0, growth),
        );
    }
    bytes[entry.data.start..entry.data.start + payload.len()].copy_from_slice(payload);
    let start = HEADER_BYTES + surface * DESCRIPTOR_BYTES;
    let descriptor = &mut bytes[start..start + DESCRIPTOR_BYTES];
    descriptor[TRACK_TYPE_OFFSET] = RAW_TRACK_TYPE;
    descriptor[ALLOCATED_BYTES_RANGE].copy_from_slice(&(allocation as u32).to_be_bytes());
    descriptor[USED_BITS_RANGE].copy_from_slice(&count.to_be_bytes());
    Ok(())
}

pub fn project_raw_bits(
    packed_grid: &[u8],
    positions: &[u32],
    lap: u32,
    bits: u32,
) -> Result<Vec<u8>, u32> {
    // The centered splice keeps each seven-CCK boundary closest to the
    // same-numbered uniform boundary. Only exceptional pulses need projection.
    project(packed_grid.to_vec(), positions, lap, bits)
}

fn project(mut payload: Vec<u8>, positions: &[u32], lap: u32, bits: u32) -> Result<Vec<u8>, u32> {
    clear_padding(&mut payload, bits);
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
