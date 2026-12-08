//! Interpret a closed magnetic recording for ordinary and Extended ADFs.

use super::mfm::{decode_amiga_sector, MFM_SYNC_WORD, PREAMBLE_BYTES, RAW_MFM_SECTOR_BYTES};
use super::{DiskImageFormat, Format, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};
use machine_loop::floppy::{nominal_turn_cck, MagneticRecording, RAW_CELL_HZ, TRACK_BITS};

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
    pub(super) surface: u8,
    pub(super) bits: u32,
    pub(super) mask: Vec<u8>,
    pub(super) values: Vec<u8>,
    pub(super) conflicting_bit: Option<u32>,
}

#[derive(Clone, Copy)]
struct RawBit {
    one: bool,
    cell: u32,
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

/// Recover each run of zeros from the time between consecutive pulses,
/// including the pair on opposite sides of INDEX.
fn recover_bits(pulses: &[u64], clock_hz: u32) -> Vec<RawBit> {
    let cell_width = u64::from(clock_hz);
    let circumference = u64::from(TRACK_BITS) * cell_width;
    let mut bits = Vec::with_capacity(TRACK_BITS as usize);
    for (i, &pulse) in pulses.iter().enumerate() {
        let next = pulses
            .get(i + 1)
            .copied()
            .unwrap_or_else(|| pulses[0] + circumference);
        let gap = next - pulse;
        let cells = ((gap + cell_width / 2) / cell_width).max(1);
        for offset in 0..cells {
            let position = (pulse + gap * offset / cells) % circumference;
            bits.push(RawBit {
                one: offset == 0,
                cell: (position / cell_width) as u32,
            });
        }
    }
    bits
}

struct SectorOnTrack {
    number: usize,
    start: u32,
    end: u32,
    data: [u8; SECTOR_DATA_BYTES],
}

fn sectors_on_track(pulses: &[u64], surface: u8, clock_hz: u32) -> Vec<SectorOnTrack> {
    const SYNC_PAIR: u32 = ((MFM_SYNC_WORD as u32) << 16) | MFM_SYNC_WORD as u32;
    const SECTOR_FROM_SYNC: usize = RAW_MFM_SECTOR_BYTES - PREAMBLE_BYTES;
    let bits = recover_bits(pulses, clock_hz);
    if bits.len() < SECTOR_FROM_SYNC * 8 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut window = 0u32;
    // Each possible sync start, including those crossing the end of this turn.
    for i in 0..bits.len() + 31 {
        window = (window << 1) | u32::from(bits[i % bits.len()].one);
        if i < 31 || window != SYNC_PAIR {
            continue;
        }
        let sync = i - 31;
        let mut bytes = [0; SECTOR_FROM_SYNC];
        for (byte, out) in bytes.iter_mut().enumerate() {
            for bit in 0..8 {
                *out = (*out << 1) | u8::from(bits[(sync + byte * 8 + bit) % bits.len()].one);
            }
        }
        if let Ok((track, number, data)) = decode_amiga_sector(&bytes) {
            if track == surface && usize::from(number) < SECTORS_PER_TRACK {
                // Include the preamble and the final written cell at a splice.
                let start = bits[(bits.len() + sync - PREAMBLE_BYTES * 8) % bits.len()].cell;
                let end = bits[(sync + SECTOR_FROM_SYNC * 8) % bits.len()].cell;
                result.push(SectorOnTrack {
                    number: usize::from(number),
                    start,
                    end,
                    data,
                });
            }
        }
    }
    result
}

fn sector_occurrences(sectors: &[SectorOnTrack]) -> [usize; SECTORS_PER_TRACK] {
    let mut counts = [0; SECTORS_PER_TRACK];
    for sector in sectors {
        counts[sector.number] += 1;
    }
    counts
}

pub(super) fn complete_sectors(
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
    let sectors = sectors_on_track(&pulses, surface, clock_hz);
    let counts = sector_occurrences(&sectors);
    sectors
        .into_iter()
        .filter(move |sector| counts[sector.number] == 1)
        .map(|sector| (sector.number, sector.data))
}

fn raw_bit_at(tick: u32, lap: u32, bits: u32) -> u32 {
    let boundary = (u64::from(tick) * u64::from(bits) + u64::from(lap / 2)) / u64::from(lap);
    (boundary as u32 + bits - 1) % bits
}

pub(super) fn complete_raw_bits(positions: &[u32], lap: u32, bits: u32) -> Result<Vec<u8>, u32> {
    let mut payload = vec![0; bits.div_ceil(8) as usize];
    let mut conflict = None;
    for &tick in positions {
        let bit = raw_bit_at(tick, lap, bits);
        let byte = &mut payload[(bit / 8) as usize];
        let flag = 0x80 >> (bit % 8);
        if *byte & flag != 0 {
            conflict = Some(conflict.map_or(bit, |earlier: u32| earlier.min(bit)));
        }
        *byte |= flag;
    }
    conflict.map_or(Ok(payload), Err)
}

fn project_raw(recording: &mut MagneticRecording<'_>, bits: u32) -> Option<RawTrackRecording> {
    let bytes = bits.div_ceil(8) as usize;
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
        let byte = (bit / 8) as usize;
        let flag = 0x80 >> (bit % 8);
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
                (both != 0).then(|| index as u32 * 8 + both.leading_zeros())
            });
    (conflicting_bit.is_some() || before != after).then_some(RawTrackRecording {
        conflicting_bit,
        surface: recording.surface() as u8,
        bits,
        mask,
        values: after,
    })
}

impl DiskImageFormat {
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
        let previous = sectors_on_track(&nominal_pulses(before, clock_hz), surface, clock_hz);
        let current = sectors_on_track(
            &nominal_pulses(|cell| after[cell], clock_hz),
            surface,
            clock_hz,
        );
        let counts = sector_occurrences(&current);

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
