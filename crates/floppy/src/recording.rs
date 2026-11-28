//! Host observations of the magnetic medium before and after a write gate.

use crate::media::{cell_at_tick, RAW_CELL_HZ, TRACK_BITS};
use crate::mfm::{MFM_SYNC_WORD, PREAMBLE_BYTES, RAW_MFM_SECTOR_BYTES};
use crate::{
    decode_amiga_sector, FloppyController, FloppyDrive, Track, HEADS_PER_DISK, SECTORS_PER_TRACK,
    SECTOR_DATA_BYTES,
};
use config::FLOPPY_DRIVE_COUNT;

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

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenRecording {
    surface: usize,
    first_tick: u32,
    count: u32,
    // Two bits per visited angular sample: its original and most recent value.
    samples: Vec<u8>,
}

impl OpenRecording {
    fn offset(&self, tick: u32, lap: u32) -> u32 {
        if tick >= self.first_tick {
            tick - self.first_tick
        } else {
            lap - self.first_tick + tick
        }
    }

    fn record(&mut self, offset: u32, before: bool, pulse: bool) {
        let shift = (offset % 4) * 2;
        let byte = (offset / 4) as usize;
        if offset == self.count {
            self.count += 1;
            if byte == self.samples.len() {
                self.samples.push(0);
            }
            self.samples[byte] |= u8::from(before) << shift;
        }
        let bit = 2 << shift;
        if pulse {
            self.samples[byte] |= bit;
        } else {
            self.samples[byte] &= !bit;
        }
    }

    fn sample(&self, offset: u32) -> (bool, bool) {
        let pair = self.samples[(offset / 4) as usize] >> ((offset % 4) * 2);
        (pair & 1 != 0, pair & 2 != 0)
    }

    /// Install recorded samples on the freshly opened file, remembering its values
    /// for the comparison when this gate eventually closes.
    fn rebase(&mut self, track: &mut Track, clock_hz: u32) {
        let lap = clock_hz / 5;
        for offset in 0..self.count {
            let tick = (self.first_tick + offset) % lap;
            let (cell, phase) = cell_at_tick(tick, clock_hz);
            let source = track.transition(cell, phase, clock_hz);
            let shift = (offset % 4) * 2;
            let byte = &mut self.samples[(offset / 4) as usize];
            *byte = (*byte & !(1 << shift)) | (u8::from(source) << shift);
            track.record(cell, phase, (*byte & (2 << shift)) != 0);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClosedRecording {
    drive: usize,
    clock_hz: u32,
    open: OpenRecording,
    after: Track,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RecordingObserver {
    progress: FloppyRecordingProgress,
    closed: Vec<ClosedRecording>,
}

/// Only the sample intervals physically reached by currently open write gates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FloppyRecordingProgress {
    active: [Option<OpenRecording>; FLOPPY_DRIVE_COUNT],
}

impl FloppyController {
    pub fn enable_floppy_recording_observer(&mut self) {
        self.observer.get_or_insert_with(RecordingObserver::default);
    }

    /// Keep the receiving session's host observation setting when installing state.
    pub fn adopt_observer_setting(&mut self, previous: &Self) {
        if previous.observer.is_some() {
            self.enable_floppy_recording_observer();
        } else {
            self.observer = None;
        }
    }

    pub fn floppy_recording_progress(&self) -> FloppyRecordingProgress {
        self.observer
            .as_ref()
            .map(|o| o.progress.clone())
            .unwrap_or_default()
    }

    /// A full snapshot already contains the magnetic changes made before capture.
    pub fn restore_floppy_recording_progress(&mut self, progress: FloppyRecordingProgress) {
        if let Some(observer) = &mut self.observer {
            observer.closed.clear();
            observer.progress = progress;
        }
    }

    /// Manual slots rebuild surfaces from current files before applying this span.
    pub fn restore_manual_recording_progress(&mut self, mut progress: FloppyRecordingProgress) {
        for (active, drive) in progress.active.iter_mut().zip(&mut self.drives) {
            if let Some(open) = active {
                if let Some(track) = drive
                    .track_data
                    .as_mut()
                    .and_then(|tracks| tracks.get_mut(open.surface))
                {
                    open.rebase(track, drive.motion.clock_hz);
                } else {
                    *active = None;
                }
            }
        }
        self.restore_floppy_recording_progress(progress);
    }

    pub fn take_floppy_recordings(&mut self) -> Vec<FloppyRecording> {
        self.observer
            .as_mut()
            .map(|observer| {
                observer
                    .closed
                    .drain(..)
                    .map(ClosedRecording::decode)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn finish_floppy_recording(&mut self, index: usize) {
        if let (Some(observer), Some(drive)) = (&mut self.observer, self.drives.get(index)) {
            observer.finish(index, drive);
        }
    }

    pub fn finish_floppy_recordings(&mut self) {
        if let Some(observer) = &mut self.observer {
            for (index, drive) in self.drives.iter().enumerate() {
                observer.finish(index, drive);
            }
        }
    }
}

impl RecordingObserver {
    pub(super) fn sample(
        &mut self,
        index: usize,
        surface: usize,
        lap: u32,
        tick: u32,
        before: bool,
        pulse: bool,
    ) {
        let open = self.progress.active[index].get_or_insert_with(|| OpenRecording {
            surface,
            first_tick: tick,
            count: 0,
            samples: Vec::with_capacity(lap.div_ceil(4) as usize),
        });
        open.record(open.offset(tick, lap), before, pulse);
    }

    pub(super) fn finish_if_head_changed(
        &mut self,
        index: usize,
        drive: &FloppyDrive,
        writing: bool,
    ) {
        let surface =
            usize::from(drive.cylinder) * usize::from(HEADS_PER_DISK) + usize::from(drive.side);
        if self.progress.active[index]
            .as_ref()
            .is_some_and(|open| !writing || open.surface != surface)
        {
            self.finish(index, drive);
        }
    }

    fn finish(&mut self, index: usize, drive: &FloppyDrive) {
        let Some(open) = self.progress.active[index].take() else {
            return;
        };
        if let Some(after) = drive
            .tracks()
            .as_ref()
            .and_then(|tracks| tracks.get(open.surface))
        {
            self.closed.push(ClosedRecording {
                drive: index,
                clock_hz: drive.motion.clock_hz,
                open,
                after: after.clone(),
            });
        }
    }
}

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

impl ClosedRecording {
    fn project_raw(&self, bits: u32) -> Option<RawTrackRecording> {
        let bytes = bits.div_ceil(8) as usize;
        let mut mask = vec![0; bytes];
        let mut before = vec![0; bytes];
        let mut after = vec![0; bytes];
        let mut collisions = vec![0; bytes];
        let lap = self.clock_hz / 5;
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
                let pulse = self.after.transition(cell, phase, self.clock_hz);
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

    fn decode(self) -> FloppyRecording {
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
        if let Some(bits) = self.after.extended_bit_count() {
            result.raw = self.project_raw(bits);
            return result;
        }
        let after = self.after;
        let mut before = after.clone();
        for offset in 0..self.open.count {
            let tick = (self.open.first_tick + offset) % (self.clock_hz / 5);
            let (cell, phase) = cell_at_tick(tick, self.clock_hz);
            before.record(cell, phase, self.open.sample(offset).0);
        }
        if before == after {
            return result;
        }
        let surface = self.open.surface as u8;
        let previous = sectors_on_track(&before, surface, self.clock_hz);
        let current = sectors_on_track(&after, surface, self.clock_hz);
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
