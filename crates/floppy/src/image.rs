//! Structure and update rules for ordinary DD ADF and single-revolution UAE-1ADF.
use crate::media::{encode_disk, encode_sector_bytes, Track, TRACK_BITS};
use crate::{
    FloppyDisk, FloppyRecording, RawTrackRecording, FORMATTED_DISK_BYTES, SECTORS_PER_TRACK,
    SECTOR_DATA_BYTES, TRACKS_PER_DISK,
};
use std::ops::Range;

pub const MAX_ADF_BYTES: usize = 32 * 1024 * 1024;
const HEADER_BYTES: usize = 12;
const DESCRIPTOR_BYTES: usize = 12;
const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
// WinUAE treats tracks over 20,000 bytes as high density.
pub(super) const MAX_DD_BYTES: usize = 20_000;
const MAX_DD_BITS: u32 = (MAX_DD_BYTES * 8) as u32;

struct Entry {
    normal: bool,
    bits: u32,
    data: Range<usize>,
}

enum Image {
    Ordinary,
    Extended(Vec<Entry>),
}

impl Image {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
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
        let count = usize::from(u16::from_be_bytes([header[10], header[11]]));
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
            if descriptor[2] != 0 {
                return Err(invalid("multiple revolutions are unsupported"));
            }
            let normal = match descriptor[3] {
                0 => true,
                1 => false,
                _ => return Err(invalid("unsupported track type")),
            };
            let allocation =
                u32::from_be_bytes([descriptor[4], descriptor[5], descriptor[6], descriptor[7]])
                    as usize;
            let bits =
                u32::from_be_bytes([descriptor[8], descriptor[9], descriptor[10], descriptor[11]]);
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

/// Check the complete container without expanding its magnetic surfaces.
pub fn validate_adf(bytes: &[u8]) -> Result<(), String> {
    Image::parse(bytes).map(|_| ())
}

impl Entry {
    fn grid(&self, surface: usize, bytes: &[u8]) -> (u32, Vec<u8>) {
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

impl FloppyDisk {
    pub fn from_adf(bytes: &[u8]) -> Result<Self, String> {
        let tracks = match Image::parse(bytes)? {
            Image::Ordinary => encode_disk(bytes),
            Image::Extended(entries) => (0..TRACKS_PER_DISK)
                .map(|index| {
                    let (bits, raw) = entries.get(index).map_or_else(
                        || (TRACK_BITS, vec![0; (TRACK_BITS / 8) as usize]),
                        |entry| entry.grid(index, bytes),
                    );
                    Track::extended(bits, raw)
                })
                .collect(),
        };
        Ok(Self {
            tracks,
            write_protected: false,
        })
    }
}

impl FloppyRecording {
    /// Merge this gate's changes into the file the host currently has permission to write.
    pub fn apply_to(&self, bytes: &mut Vec<u8>) -> Result<(), String> {
        match (Image::parse(bytes)?, &self.raw) {
            (Image::Ordinary, None) => {
                if self.sectors.iter().any(|s| {
                    usize::from(s.track) >= TRACKS_PER_DISK
                        || usize::from(s.sector) >= SECTORS_PER_TRACK
                }) {
                    return Err("Recorded sector is outside the ordinary ADF geometry".into());
                }
                for sector in &self.sectors {
                    let offset = (usize::from(sector.track) * SECTORS_PER_TRACK
                        + usize::from(sector.sector))
                        * SECTOR_DATA_BYTES;
                    bytes[offset..offset + SECTOR_DATA_BYTES].copy_from_slice(&sector.data);
                }
                Ok(())
            }
            (Image::Extended(entries), Some(raw)) => raw.apply(bytes, &entries),
            (_, _) if self.is_empty() => Ok(()),
            _ => Err("The bound disk image format changed during recording".into()),
        }
    }
}

impl RawTrackRecording {
    fn apply(&self, bytes: &mut Vec<u8>, entries: &[Entry]) -> Result<(), String> {
        let surface = usize::from(self.surface);
        if let Some(bit) = self.conflicting_bit {
            return Err(format!("UAE-1ADF track {surface}, bit {bit}: two magnetic transitions cannot fit in one raw bit"));
        }
        let entry = entries
            .get(surface)
            .ok_or("The current UAE-1ADF has no descriptor for the recorded surface")?;
        let (count, mut payload) = entry.grid(surface, bytes);
        if count != self.bits {
            return Err("The current UAE-1ADF raw track length changed during recording".into());
        }
        for ((byte, mask), value) in payload.iter_mut().zip(&self.mask).zip(&self.values) {
            *byte = (*byte & !mask) | (value & mask);
        }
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
        bytes[entry.data.start..entry.data.start + payload.len()].copy_from_slice(&payload);
        let d = HEADER_BYTES + surface * DESCRIPTOR_BYTES;
        bytes[d + 3] = 1;
        bytes[d + 4..d + 8].copy_from_slice(&(allocation as u32).to_be_bytes());
        bytes[d + 8..d + 12].copy_from_slice(&count.to_be_bytes());
        Ok(())
    }
}
