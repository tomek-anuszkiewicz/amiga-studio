//! Host observations of the magnetic medium before and after a write gate.

use crate::media::{cell_at_tick, nominal_turn_cck, RAW_CELL_HZ, TRACK_BITS};
use crate::mfm::{MFM_SYNC_WORD, PREAMBLE_BYTES, RAW_MFM_SECTOR_BYTES};
use crate::{
    decode_amiga_sector, FloppyController, FloppyDrive, Track, HEADS_PER_DISK, SECTORS_PER_TRACK,
    SECTOR_DATA_BYTES,
};
use config::{VideoStandard, FLOPPY_DRIVE_COUNT};

const BITS_PER_SAMPLE: u32 = 2;
const SAMPLES_PER_BYTE: u32 = u8::BITS / BITS_PER_SAMPLE;
const BIT_BEFORE: u8 = 1;
const BIT_AFTER: u8 = 2;

const fn packed_bytes(count: u32) -> usize {
    count.div_ceil(SAMPLES_PER_BYTE) as usize
}

fn sample_bits(offset: u32) -> (usize, u8, u8) {
    let shift = (offset % SAMPLES_PER_BYTE) * BITS_PER_SAMPLE;
    (
        (offset / SAMPLES_PER_BYTE) as usize,
        BIT_BEFORE << shift,
        BIT_AFTER << shift,
    )
}

const SAMPLE_BYTES: usize = packed_bytes(nominal_turn_cck(VideoStandard::Ntsc.color_clock_hz()));
// Covers a playback portion, including startup alignment and its input budget.
const RESERVED_CCKS: usize = 96_000;
// Each drive can close one carried full turn, then one nonempty gate per
// new sample. Even one-sample gates occupy a whole packed byte each.
const GATE_CAPACITY: usize = FLOPPY_DRIVE_COUNT * (1 + RESERVED_CCKS);
const PACKED_BYTE_CAPACITY: usize = FLOPPY_DRIVE_COUNT * (SAMPLE_BYTES + RESERVED_CCKS);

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
struct OpenRecording<Samples = Box<[u8]>> {
    surface: usize,
    first_tick: u32,
    count: u32,
    // Two bits per visited angular sample: its original and most recent value.
    samples: Samples,
}

impl OpenRecording {
    fn new() -> Self {
        Self {
            surface: 0,
            first_tick: 0,
            count: 0,
            samples: vec![0; SAMPLE_BYTES].into_boxed_slice(),
        }
    }

    fn progress(&self) -> Option<Self> {
        (self.count != 0).then(|| Self {
            surface: self.surface,
            first_tick: self.first_tick,
            count: self.count,
            samples: Box::from(&self.samples[..packed_bytes(self.count)]),
        })
    }

    fn record(&mut self, offset: u32, before: bool, pulse: bool) {
        let (byte, before_bit, after_bit) = sample_bits(offset);
        let packed = &mut self.samples[byte];
        if offset == self.count {
            self.count += 1;
            if before_bit == BIT_BEFORE {
                *packed = 0;
            }
            if before {
                *packed |= before_bit;
            }
        }
        if pulse {
            *packed |= after_bit;
        } else {
            *packed &= !after_bit;
        }
    }

    /// Install recorded samples on the freshly opened file, remembering its values
    /// for the comparison when this gate eventually closes.
    fn rebase(&mut self, track: &mut Track, clock_hz: u32) {
        let lap = nominal_turn_cck(clock_hz);
        for offset in 0..self.count {
            let tick = (self.first_tick + offset) % lap;
            let (cell, phase) = cell_at_tick(tick, clock_hz);
            let source = track.transition(cell, phase, clock_hz);
            let (byte, before_bit, after_bit) = sample_bits(offset);
            let packed = &mut self.samples[byte];
            if source {
                *packed |= before_bit;
            } else {
                *packed &= !before_bit;
            }
            track.record(cell, phase, *packed & after_bit != 0);
        }
    }
}

impl<Samples: AsRef<[u8]>> OpenRecording<Samples> {
    fn offset(&self, tick: u32, lap: u32) -> u32 {
        if tick >= self.first_tick {
            tick - self.first_tick
        } else {
            lap - self.first_tick + tick
        }
    }

    fn sample(&self, offset: u32) -> (bool, bool) {
        let (byte, before_bit, after_bit) = sample_bits(offset);
        let packed = self.samples.as_ref()[byte];
        (packed & before_bit != 0, packed & after_bit != 0)
    }

    fn rewind(&self, track: &mut Track, clock_hz: u32) {
        let lap = nominal_turn_cck(clock_hz);
        for offset in 0..self.count {
            let tick = (self.first_tick + offset) % lap;
            let (cell, phase) = cell_at_tick(tick, clock_hz);
            track.record(cell, phase, self.sample(offset).0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClosedGate {
    drive: u8,
    surface: u8,
    first_tick: u32,
    count: u32,
    clock_hz: u32,
}

struct ClosedRecording<'a> {
    drive: usize,
    clock_hz: u32,
    open: OpenRecording<&'a [u8]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Recording {
    #[default]
    Disabled,
    Prepared(Box<FloppyRecordingProgress>),
    Live(Box<RecordingObserver>),
}

impl Recording {
    pub(super) fn observer(&mut self) -> Option<&mut RecordingObserver> {
        match self {
            Self::Live(observer) => Some(observer),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecordingObserver {
    active: [OpenRecording; FLOPPY_DRIVE_COUNT],
    closed: Vec<ClosedGate>,
    samples: Vec<u8>,
    // Completed observations whose medium was about to become mutable at a host boundary.
    detached: Vec<FloppyRecording>,
}

/// Occupied entries and allocated capacity of the two queues used on drive clocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordingStorage {
    pub gates: usize,
    pub gate_capacity: usize,
    pub sample_bytes: usize,
    pub sample_capacity: usize,
}

impl RecordingObserver {
    pub(super) fn storage(&self) -> RecordingStorage {
        RecordingStorage {
            gates: self.closed.len(),
            gate_capacity: self.closed.capacity(),
            sample_bytes: self.samples.len(),
            sample_capacity: self.samples.capacity(),
        }
    }
}

/// Only the sample intervals physically reached by currently open write gates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FloppyRecordingProgress {
    active: [Option<OpenRecording>; FLOPPY_DRIVE_COUNT],
}

impl FloppyController {
    pub(super) fn start_floppy_recording_observer(&mut self) {
        let mut observer = Box::new(RecordingObserver::new());
        if let Recording::Prepared(progress) = core::mem::take(&mut self.recording) {
            observer.restore(*progress);
        }
        self.recording = Recording::Live(observer);
    }

    /// Move the running session's reservation into its replacement after a load.
    pub(super) fn reuse_floppy_recording_observer(&mut self, previous: &mut Self) {
        let Recording::Live(observer) = core::mem::take(&mut previous.recording) else {
            self.recording = Recording::Disabled;
            return;
        };
        let progress = match core::mem::replace(&mut self.recording, Recording::Live(observer)) {
            Recording::Prepared(progress) => *progress,
            Recording::Live(incoming) => incoming.progress(),
            Recording::Disabled => FloppyRecordingProgress::default(),
        };
        self.restore_floppy_recording_progress(progress);
    }

    pub(super) fn floppy_recording_progress(&self) -> FloppyRecordingProgress {
        match &self.recording {
            Recording::Live(observer) => observer.progress(),
            Recording::Prepared(progress) => (**progress).clone(),
            Recording::Disabled => FloppyRecordingProgress::default(),
        }
    }

    /// A full snapshot already contains the magnetic changes made before capture.
    pub(super) fn restore_floppy_recording_progress(&mut self, progress: FloppyRecordingProgress) {
        if let Some(observer) = self.recording.observer() {
            observer.restore(progress);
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
        if let Some(observer) = self.recording.observer() {
            observer.restore(progress);
        } else {
            self.recording = Recording::Prepared(Box::new(progress));
        }
    }

    pub(super) fn take_floppy_recordings(&mut self) -> Vec<FloppyRecording> {
        if let Some(observer) = self.recording.observer() {
            observer.decode(&self.drives);
            core::mem::take(&mut observer.detached)
        } else {
            Vec::new()
        }
    }

    /// Keep observations tied to the old medium before giving the host mutable access.
    pub(super) fn detach_closed_recordings(&mut self) {
        if let Some(observer) = self.recording.observer() {
            observer.decode(&self.drives);
        }
    }

    pub(super) fn finish_floppy_recording(&mut self, index: usize) {
        if let (Some(observer), Some(drive)) = (self.recording.observer(), self.drives.get(index)) {
            observer.finish(index, drive);
        }
    }

    pub(super) fn finish_floppy_recordings(&mut self) {
        if let Some(observer) = self.recording.observer() {
            for (index, drive) in self.drives.iter().enumerate() {
                observer.finish(index, drive);
            }
        }
    }
}

impl RecordingObserver {
    fn new() -> Self {
        Self {
            active: core::array::from_fn(|_| OpenRecording::new()),
            closed: Vec::with_capacity(GATE_CAPACITY),
            samples: Vec::with_capacity(PACKED_BYTE_CAPACITY),
            detached: Vec::new(),
        }
    }

    fn decode(&mut self, drives: &[FloppyDrive; FLOPPY_DRIVE_COUNT]) {
        if self.closed.is_empty() {
            return;
        }
        let start = self.detached.len();
        let mut tracks = std::collections::BTreeMap::new();
        let mut end = self.samples.len();
        // Undo later writes on private copies to recover the surface at each closure.
        for gate in self.closed.iter().rev() {
            let drive = usize::from(gate.drive);
            let surface = usize::from(gate.surface);
            let length = packed_bytes(gate.count);
            let open = OpenRecording {
                surface,
                first_tick: gate.first_tick,
                count: gate.count,
                samples: &self.samples[end - length..end],
            };
            end -= length;
            let track = tracks.entry((drive, surface)).or_insert_with(|| {
                // A closure is enqueued only for a mounted track. Host edits
                // detach this queue before they can replace or eject that track.
                let mut track =
                    drives[drive].tracks().as_deref().unwrap_or_default()[surface].clone();
                let active = &self.active[drive];
                if active.surface == surface {
                    active.rewind(&mut track, gate.clock_hz);
                }
                track
            });
            let recording = ClosedRecording {
                drive,
                clock_hz: gate.clock_hz,
                open,
            };
            self.detached.push(recording.decode(track));
            recording.open.rewind(track, gate.clock_hz);
        }
        self.detached[start..].reverse();
        self.closed.clear();
        self.samples.clear();
    }

    fn progress(&self) -> FloppyRecordingProgress {
        FloppyRecordingProgress {
            active: self.active.each_ref().map(OpenRecording::progress),
        }
    }

    fn restore(&mut self, progress: FloppyRecordingProgress) {
        self.detached.clear();
        self.closed.clear();
        self.samples.clear();
        for (open, saved) in self.active.iter_mut().zip(progress.active) {
            open.count = 0;
            if let Some(saved) = saved {
                open.surface = saved.surface;
                open.first_tick = saved.first_tick;
                open.count = saved.count;
                open.samples[..saved.samples.len()].copy_from_slice(&saved.samples);
            }
        }
    }

    pub(super) fn sample(
        &mut self,
        index: usize,
        surface: usize,
        lap: u32,
        tick: u32,
        before: bool,
        pulse: bool,
    ) {
        let open = &mut self.active[index];
        if open.count == 0 {
            open.surface = surface;
            open.first_tick = tick;
        }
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
        let open = &self.active[index];
        if open.count != 0 && (!writing || open.surface != surface) {
            self.finish(index, drive);
        }
    }

    fn finish(&mut self, index: usize, drive: &FloppyDrive) {
        let open = &mut self.active[index];
        if open.count == 0 {
            return;
        }
        if drive
            .tracks()
            .as_ref()
            .is_some_and(|tracks| open.surface < tracks.len())
        {
            let bytes = packed_bytes(open.count);
            if self.closed.len() >= GATE_CAPACITY
                || bytes > PACKED_BYTE_CAPACITY - self.samples.len()
            {
                config::fatal_emulation_error(format_args!(
                    "Floppy recording queue overflow on DF{index}: {} of {GATE_CAPACITY} gates, {} of {PACKED_BYTE_CAPACITY} sample bytes, next gate needs {bytes} bytes",
                    self.closed.len(), self.samples.len(),
                ));
            }
            self.closed.push(ClosedGate {
                drive: index as u8,
                surface: open.surface as u8,
                first_tick: open.first_tick,
                count: open.count,
                clock_hz: drive.motion.clock_hz,
            });
            self.samples.extend_from_slice(&open.samples[..bytes]);
        }
        open.count = 0;
    }
}

impl Clone for RecordingObserver {
    fn clone(&self) -> Self {
        // Vec::clone copies occupied entries but drops their spare reservation.
        let mut closed = Vec::with_capacity(GATE_CAPACITY);
        closed.extend_from_slice(&self.closed);
        let mut samples = Vec::with_capacity(PACKED_BYTE_CAPACITY);
        samples.extend_from_slice(&self.samples);
        Self {
            active: self.active.clone(),
            closed,
            samples,
            detached: self.detached.clone(),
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

    fn decode(&self, after: &Track) -> FloppyRecording {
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
