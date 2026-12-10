//! Interpret the changes made during a single magnetic write gate.

#![allow(dead_code)]

#[path = "../../src/adf.rs"]
mod adf;
#[path = "../../src/extended_adf.rs"]
mod extended_adf;
#[path = "../../src/image.rs"]
mod image;
#[path = "../../src/magnetic.rs"]
mod magnetic;
#[path = "../../src/mfm.rs"]
mod mfm;

use super::drive::{nominal_turn_cck, MagneticRecording, RAW_CELL_HZ, TRACKS_PER_DISK, TRACK_BITS};
use extended_adf::{raw_collision, write_raw_track, Entry};
use floppy_image::{FORMATTED_DISK_BYTES, MAX_ADF_BYTES, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};
use image::{Format, Image};
use magnetic::{raw_bit_at, raw_bit_location, sector_occurrences, sectors_on_track};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedSector {
    pub track: u8,
    pub sector: u8,
    pub data: [u8; SECTOR_DATA_BYTES],
}

/// A single drive's completed recording, in order of gate closure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloppyRecording {
    pub drive: usize,
    pub sectors: Vec<RecordedSector>,
    pub raw: Option<RawTrackRecording>,
}

impl FloppyRecording {
    pub fn is_empty(&self) -> bool {
        self.sectors.is_empty() && self.raw.is_none()
    }
}

/// Which bits of a particular Extended ADF track the recording may replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawTrackRecording {
    surface: u8,
    bits: u32,
    mask: Vec<u8>,
    values: Vec<u8>,
    conflicting_bit: Option<u32>,
}

/// A prepared cell's pulse is at its trailing boundary (slot zero). A written
/// pulse can lie between boundaries.
fn nominal_pulses(samples_at: impl Fn(usize) -> u8, clock_hz: u32) -> Vec<u64> {
    let cell_width = u64::from(clock_hz);
    let mut pulses = Vec::new();
    for cell in 0..TRACK_BITS {
        let samples = samples_at(cell as usize);
        let start = u64::from(cell) * cell_width;
        let mut inside = samples & !1;
        while inside != 0 {
            let slot = inside.trailing_zeros();
            pulses.push(start + u64::from(slot) * u64::from(RAW_CELL_HZ));
            inside &= inside - 1;
        }
        if samples & 1 != 0 {
            pulses.push(start + cell_width);
        }
    }
    pulses
}

fn project_raw(recording: &mut MagneticRecording<'_>, bits: u32) -> Option<RawTrackRecording> {
    let bytes = bits.div_ceil(u8::BITS) as usize;
    let mut mask = vec![0; bytes];
    let mut before = vec![0; bytes];
    let mut after = vec![0; bytes];
    let mut collisions = vec![0; bytes];
    let lap = nominal_turn_cck(recording.clock_hz());
    // Each pulse belongs to the nearest trailing boundary of a raw bit.
    // Also read the unvisited samples in the bins at either end of the gate.
    let margin = lap.div_ceil(bits);
    let start = (recording.first_tick() + lap - margin) % lap;
    for distance in 0..lap.min(recording.count() + 2 * margin) {
        let tick = (start + distance) % lap;
        let bit = raw_bit_at(tick, lap, bits);
        let (byte, flag) = raw_bit_location(bit);
        let offset = (tick + lap - recording.first_tick()) % lap;
        let (old, new) = if offset < recording.count() {
            mask[byte] |= flag;
            recording.sample(offset)
        } else {
            let clock = recording.clock_hz();
            let pulse = recording.track().pulse_at(tick, clock);
            (pulse, pulse)
        };
        if old {
            before[byte] |= flag;
        }
        if new {
            collisions[byte] |= after[byte] & flag;
            after[byte] |= flag;
        }
    }
    let conflicting_bit =
        collisions
            .iter()
            .zip(&mask)
            .enumerate()
            .find_map(|(index, (&duplicates, &touched))| {
                let both: u8 = duplicates & touched;
                (both != 0).then(|| index as u32 * u8::BITS + both.leading_zeros())
            });
    (conflicting_bit.is_some() || before != after).then_some(RawTrackRecording {
        conflicting_bit,
        surface: recording.surface() as u8,
        bits,
        mask,
        values: after,
    })
}

pub struct RecordingFormat(Format);

struct SectorOnTrack {
    number: usize,
    data: [u8; SECTOR_DATA_BYTES],
    start: u32,
    end: u32,
}

impl RecordingFormat {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Ok(Self(Image::parse(bytes)?.format()))
    }

    /// Interpret a physical gate in the format of the medium that received it.
    pub fn interpret(&self, recording: &mut MagneticRecording<'_>) -> FloppyRecording {
        let mut result = FloppyRecording {
            drive: recording.drive(),
            sectors: Vec::new(),
            raw: None,
        };
        if !(0..recording.count()).any(|offset| {
            let (before, after) = recording.sample(offset);
            before != after
        }) {
            return result;
        }
        if let Format::Extended(grids) = &self.0 {
            let bits = grids
                .get(recording.surface())
                .copied()
                .unwrap_or(TRACK_BITS);
            result.raw = project_raw(recording, bits);
            return result;
        }
        let surface = recording.surface() as u8;
        let clock_hz = recording.clock_hz();
        // Keep only the nominal pulse masks for the after image. Rewind the same
        // physical track to compare the original masks over each sector's span.
        let track = recording.track();
        let after: Vec<u8> = (0..TRACK_BITS as usize)
            .map(|cell| track.nominal_cell_samples(cell).unwrap_or_default())
            .collect();
        let original = recording.track_before();
        let before = |cell| original.nominal_cell_samples(cell).unwrap_or_default();
        if after
            .iter()
            .enumerate()
            .all(|(cell, &mask)| mask == before(cell))
        {
            return result;
        }
        let with_span = |number, data, start, end| SectorOnTrack {
            number,
            data,
            start,
            end,
        };
        let previous = sectors_on_track(
            &nominal_pulses(before, clock_hz),
            surface,
            clock_hz,
            with_span,
        );
        let current = sectors_on_track(
            &nominal_pulses(|cell| after[cell], clock_hz),
            surface,
            clock_hz,
            with_span,
        );
        let counts = sector_occurrences(current.iter().map(|sector| sector.number));

        // A sector becomes eligible only if its own angular interval changed.
        // Removing a duplicate elsewhere does not authorize writing the survivor.
        for sector in current {
            if counts[sector.number] != 1
                || previous
                    .iter()
                    .any(|old| old.number == sector.number && old.data == sector.data)
            {
                continue;
            }
            // The prepared pulse at cell i's terminal boundary belongs to i.
            let first = (sector.start + TRACK_BITS - 1) % TRACK_BITS;
            let length = (sector.end + TRACK_BITS - first) % TRACK_BITS;
            let changed = (0..=length).any(|delta| {
                let cell = ((first + delta) % TRACK_BITS) as usize;
                before(cell) != after[cell]
            });
            if changed {
                result.sectors.push(RecordedSector {
                    track: surface,
                    sector: sector.number as u8,
                    data: sector.data,
                });
            }
        }
        result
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
