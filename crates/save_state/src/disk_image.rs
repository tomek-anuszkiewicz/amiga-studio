//! Structure and update rules for ordinary DD ADF and single-revolution UAE-1ADF.
pub mod mfm;
mod recording;
pub use recording::{FloppyRecording, RawTrackRecording, RecordedSector};

use machine_loop::config::VideoStandard;
use machine_loop::floppy::{
    nominal_turn_cck, FloppyDisk, FloppyDrive, Track, TRACKS_PER_DISK, TRACK_BITS,
};
use std::borrow::Borrow;
use std::ops::Range;

pub const SECTORS_PER_TRACK: usize = 11;
pub const SECTOR_DATA_BYTES: usize = 512;
pub const FORMATTED_DISK_BYTES: usize = TRACKS_PER_DISK * SECTORS_PER_TRACK * SECTOR_DATA_BYTES; // 901,120 bytes (880 KB)

pub const MAX_ADF_BYTES: usize = 32 * 1024 * 1024;
const HEADER_BYTES: usize = 12;
const DESCRIPTOR_BYTES: usize = 12;
const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
// WinUAE treats tracks over 20,000 bytes as high density.
const MAX_DD_BYTES: usize = 20_000;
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

/// Projection grid of the mounted source, retained even if its file changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskImageFormat(Format);

pub type DiskImageFormats = [Option<DiskImageFormat>; machine_loop::config::FLOPPY_DRIVE_COUNT];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Format {
    Ordinary,
    Extended(Box<[u32]>),
}

impl DiskImageFormat {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Ok(Image::parse(bytes)?.format())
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
                for (number, data) in
                    recording::complete_sectors(impulse_positions, surface as u8, clock_hz)
                {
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
                let mut payload = recording::complete_raw_bits(impulse_positions, lap, count)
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
    fn format(&self) -> DiskImageFormat {
        DiskImageFormat(match self {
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
        })
    }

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

pub(crate) fn prepare_with_format(bytes: &[u8]) -> Result<(FloppyDisk, DiskImageFormat), String> {
    let image = Image::parse(bytes)?;
    Ok((image.prepare(bytes)?, image.format()))
}

/// Compare a live or saved drive, including its written tracks, with a source image.
pub fn tracks_match_adf<Tracks: Borrow<Option<Vec<Track>>>>(
    drive: &FloppyDrive<Tracks>,
    bytes: &[u8],
) -> Option<bool> {
    Some(drive.tracks().borrow().as_ref() == Some(&prepare_adf(bytes).ok()?.into_tracks()))
}

fn encode_sector_bytes(track: u8, source: &[u8]) -> Vec<u8> {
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
            return Err(raw_collision(surface, bit));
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
        write_raw_track(bytes, entry, surface, count, &payload)
    }
}

fn raw_collision(surface: usize, bit: u32) -> String {
    format!(
        "UAE-1ADF track {surface}, bit {bit}: two magnetic transitions cannot fit in one raw bit"
    )
}

fn write_raw_track(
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
    let d = HEADER_BYTES + surface * DESCRIPTOR_BYTES;
    bytes[d + 3] = 1;
    bytes[d + 4..d + 8].copy_from_slice(&(allocation as u32).to_be_bytes());
    bytes[d + 8..d + 12].copy_from_slice(&count.to_be_bytes());
    Ok(())
}
