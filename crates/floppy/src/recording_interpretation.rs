//! Interpret a closed magnetic recording for ordinary and Extended ADFs.

use super::{ClosedRecording, FloppyRecording, RawTrackRecording, RecordedSector};
use crate::media::{cell_at_tick, nominal_turn_cck, RAW_CELL_HZ, TRACK_BITS};
use crate::mfm::{MFM_SYNC_WORD, PREAMBLE_BYTES, RAW_MFM_SECTOR_BYTES};
use crate::{decode_amiga_sector, Track, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};

#[derive(Clone, Copy)]
struct RawBit {
    one: bool,
    cell: u32,
}

/// A prepared cell's pulse is at its trailing boundary (slot zero). A written
/// pulse can lie between boundaries. Recover each run of zeros from the time
/// between consecutive pulses, including the pair on opposite sides of INDEX.
fn recover_bits(track: &Track, clock_hz: u32) -> Vec<RawBit> {
    let cell_width = u64::from(clock_hz);
    let circumference = u64::from(TRACK_BITS) * cell_width;
    let mut pulses = Vec::new();
    for cell in 0..TRACK_BITS {
        let samples = track.samples(cell as usize);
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

fn sectors_on_track(track: &Track, surface: u8, clock_hz: u32) -> Vec<SectorOnTrack> {
    const SYNC_PAIR: u32 = ((MFM_SYNC_WORD as u32) << 16) | MFM_SYNC_WORD as u32;
    const SECTOR_FROM_SYNC: usize = RAW_MFM_SECTOR_BYTES - PREAMBLE_BYTES;
    let bits = recover_bits(track, clock_hz);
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

impl ClosedRecording<'_> {
    fn project_raw(&self, track: &Track, bits: u32) -> Option<RawTrackRecording> {
        let bytes = bits.div_ceil(8) as usize;
        let mut mask = vec![0; bytes];
        let mut before = vec![0; bytes];
        let mut after = vec![0; bytes];
        let mut collisions = vec![0; bytes];
        let lap = nominal_turn_cck(self.clock_hz);
        // Each pulse belongs to the nearest trailing boundary of a raw bit.
        // Also read the unvisited samples in the bins at either end of the gate.
        let margin = lap.div_ceil(bits);
        let start = (self.open.first_tick + lap - margin) % lap;
        for distance in 0..lap.min(self.open.count + 2 * margin) {
            let tick = (start + distance) % lap;
            let boundary =
                (u64::from(tick) * u64::from(bits) + u64::from(lap / 2)) / u64::from(lap);
            let bit = (boundary as u32 + bits - 1) % bits;
            let byte = (bit / 8) as usize;
            let flag = 0x80 >> (bit % 8);
            let offset = self.open.offset(tick, lap);
            let (old, new) = if offset < self.open.count {
                mask[byte] |= flag;
                self.open.sample(offset)
            } else {
                let (cell, phase) = cell_at_tick(tick, self.clock_hz);
                let pulse = track.transition(cell, phase, self.clock_hz);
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
        let conflicting_bit = collisions.iter().zip(&mask).enumerate().find_map(
            |(index, (&duplicates, &touched))| {
                let both: u8 = duplicates & touched;
                (both != 0).then(|| index as u32 * 8 + both.leading_zeros())
            },
        );
        (conflicting_bit.is_some() || before != after).then_some(RawTrackRecording {
            conflicting_bit,
            surface: self.open.surface as u8,
            bits,
            mask,
            values: after,
        })
    }

    pub(super) fn decode(&self, after: &Track) -> FloppyRecording {
        let mut result = FloppyRecording {
            drive: self.drive,
            sectors: Vec::new(),
            raw: None,
        };
        if !(0..self.open.count).any(|offset| {
            let (before, after) = self.open.sample(offset);
            before != after
        }) {
            return result;
        }
        if let Some(bits) = after.extended_bit_count() {
            result.raw = self.project_raw(after, bits);
            return result;
        }
        let mut before = after.clone();
        self.open.rewind(&mut before, self.clock_hz);
        if &before == after {
            return result;
        }
        let surface = self.open.surface as u8;
        let previous = sectors_on_track(&before, surface, self.clock_hz);
        let current = sectors_on_track(after, surface, self.clock_hz);
        let mut counts = [0; SECTORS_PER_TRACK];
        for sector in &current {
            counts[sector.number] += 1;
        }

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
                before.samples(cell) != after.samples(cell)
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
