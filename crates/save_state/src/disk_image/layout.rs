//! Parse and encode ordinary and Extended ADF track layouts.

use super::{mfm, FORMATTED_DISK_BYTES, MAX_ADF_BYTES, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};
use machine_loop::floppy::{TRACKS_PER_DISK, TRACK_BITS};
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
pub(super) const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
// WinUAE treats tracks over 20,000 bytes as high density.
const MAX_DD_BYTES: usize = 20_000;
const MAX_DD_BITS: u32 = (MAX_DD_BYTES * 8) as u32;

pub(super) struct Entry {
    normal: bool,
    bits: u32,
    data: Range<usize>,
}

pub(super) enum Image {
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
        if !bytes.starts_with(b"UAE-1ADF") {
            return if bytes.len() == FORMATTED_DISK_BYTES {
                Ok(Self::Ordinary)
            } else {
                Err(format!("Unsupported ADF length: {} bytes", bytes.len()))
            };
        }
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
                normal,
                bits,
                data: offset..end,
            });
            offset = end;
        }
        if offset != bytes.len() {
            return Err("Unexpected data after the last UAE-1ADF track allocation".into());
        }
        Ok(Self::Extended(entries))
    }
}

impl Entry {
    pub(super) fn grid(&self, surface: usize, bytes: &[u8]) -> (u32, Vec<u8>) {
        let data = &bytes[self.data.clone()];
        if self.normal {
            (
                TRACK_BITS,
                encode_sector_bytes(surface as u8, &data[..SECTOR_TRACK_BYTES]),
            )
        } else if self.bits == 0 {
            (TRACK_BITS, vec![0; (TRACK_BITS / 8) as usize])
        } else {
            (self.bits, data[..self.bits.div_ceil(8) as usize].to_vec())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Format {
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
                    .map(|entry| {
                        if entry.normal || entry.bits == 0 {
                            TRACK_BITS
                        } else {
                            entry.bits
                        }
                    })
                    .collect(),
            ),
        }
    }
}

pub(super) fn encode_sector_bytes(track: u8, source: &[u8]) -> Vec<u8> {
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

pub(super) fn raw_collision(surface: usize, bit: u32) -> String {
    format!(
        "UAE-1ADF track {surface}, bit {bit}: two magnetic transitions cannot fit in one raw bit"
    )
}

pub(super) fn write_raw_track(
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
