//! Host observations of the magnetic medium before and after a write gate.

use crate::media::{cell_at_tick, nominal_turn_cck};
use crate::{FloppyController, FloppyDrive, Track, HEADS_PER_DISK};
use config::{VideoStandard, FLOPPY_DRIVE_COUNT};

use std::collections::BTreeMap;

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

/// The magnetic surface and the samples written while one gate was open.
#[derive(Debug)]
pub struct MagneticRecording<'a> {
    drive: usize,
    clock_hz: u32,
    interval: OpenRecording<&'a [u8]>,
    work_track: &'a mut Track,
    at_closure: bool,
}

impl MagneticRecording<'_> {
    pub fn drive(&self) -> usize {
        self.drive
    }

    pub fn surface(&self) -> usize {
        self.interval.surface
    }

    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    pub fn first_tick(&self) -> u32 {
        self.interval.first_tick
    }

    pub fn count(&self) -> u32 {
        self.interval.count
    }

    /// Original and final pulse at a visited offset from the first tick.
    pub fn sample(&self, offset: u32) -> (bool, bool) {
        self.interval.sample(offset)
    }

    /// The entire surface when the gate closed, including neighboring pulses.
    pub fn track(&mut self) -> &Track {
        if !self.at_closure {
            let lap = nominal_turn_cck(self.clock_hz);
            for offset in 0..self.interval.count {
                let tick = (self.interval.first_tick + offset) % lap;
                let (cell, phase) = cell_at_tick(tick, self.clock_hz);
                self.work_track
                    .record(cell, phase, self.interval.sample(offset).1);
            }
            self.at_closure = true;
        }
        self.work_track
    }

    /// Rewind the same work track to the start of this gate.
    pub fn track_before(&mut self) -> &Track {
        if self.at_closure {
            self.interval.rewind(self.work_track, self.clock_hz);
            self.at_closure = false;
        }
        self.work_track
    }
}

/// Occupied observations detached from media before the host may edit it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MagneticRecordings(Vec<DetachedBatch>);

/// Magnetic impulses on one surface immediately after a changed gate closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MagneticTrackSnapshot {
    drive: usize,
    surface: usize,
    clock_hz: u32,
    impulse_positions: Vec<u32>,
}

impl MagneticTrackSnapshot {
    pub fn drive(&self) -> usize {
        self.drive
    }

    pub fn surface(&self) -> usize {
        self.surface
    }

    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    /// Ordered angular CCK samples over one nominal-speed turn, starting at INDEX.
    pub fn impulse_positions(&self) -> &[u32] {
        &self.impulse_positions
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DetachedBatch {
    closed: Vec<DetachedGate>,
    samples: Vec<u8>,
    tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DetachedGate {
    gate: ClosedGate,
    track_index: usize,
}

impl MagneticRecordings {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Collect every changed surface version, in order of physical gate closure.
    pub fn into_snapshots(self) -> Vec<MagneticTrackSnapshot> {
        self.map(|recording| {
            if !(0..recording.count()).any(|offset| {
                let (before, after) = recording.sample(offset);
                before != after
            }) {
                return None;
            }
            let clock_hz = recording.clock_hz();
            Some(MagneticTrackSnapshot {
                drive: recording.drive(),
                surface: recording.surface(),
                clock_hz,
                impulse_positions: recording.track().impulse_positions(clock_hz),
            })
        })
        .into_iter()
        .flatten()
        .collect()
    }

    /// Visit gates newest first within each batch to undo overlapping writes.
    /// Return the caller's results in the order the gates closed.
    pub fn map<T>(self, mut inspect: impl FnMut(&mut MagneticRecording<'_>) -> T) -> Vec<T> {
        let mut results = Vec::new();
        for mut batch in self.0 {
            let start = results.len();
            let mut end = batch.samples.len();
            for DetachedGate { gate, track_index } in batch.closed.into_iter().rev() {
                let length = packed_bytes(gate.count);
                let samples = &batch.samples[end - length..end];
                end -= length;
                let mut recording = MagneticRecording {
                    drive: usize::from(gate.drive),
                    clock_hz: gate.clock_hz,
                    interval: OpenRecording {
                        surface: usize::from(gate.surface),
                        first_tick: gate.first_tick,
                        count: gate.count,
                        samples,
                    },
                    work_track: &mut batch.tracks[track_index],
                    at_closure: true,
                };
                results.push(inspect(&mut recording));
                recording.track_before();
            }
            results[start..].reverse();
        }
        results
    }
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

    pub(super) fn has_pending(&self, drive: usize) -> bool {
        match self {
            Self::Disabled => false,
            Self::Prepared(progress) => progress.active.get(drive).is_some_and(Option::is_some),
            Self::Live(observer) => {
                observer
                    .active
                    .get(drive)
                    .is_some_and(|open| open.count != 0)
                    || observer
                        .closed
                        .iter()
                        .any(|gate| usize::from(gate.drive) == drive)
                    || observer.detached.0.iter().any(|batch| {
                        batch
                            .closed
                            .iter()
                            .any(|entry| usize::from(entry.gate.drive) == drive)
                    })
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecordingObserver {
    active: [OpenRecording; FLOPPY_DRIVE_COUNT],
    closed: Vec<ClosedGate>,
    samples: Vec<u8>,
    // Completed observations whose medium was about to become mutable at a host boundary.
    detached: MagneticRecordings,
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

    pub(super) fn take_floppy_recordings(&mut self) -> MagneticRecordings {
        if let Some(observer) = self.recording.observer() {
            observer.detach(&self.drives);
            core::mem::take(&mut observer.detached)
        } else {
            MagneticRecordings::default()
        }
    }

    /// Keep observations tied to the old medium before giving the host mutable access.
    pub(super) fn detach_closed_recordings(&mut self) {
        if let Some(observer) = self.recording.observer() {
            observer.detach(&self.drives);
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
            detached: MagneticRecordings::default(),
        }
    }

    fn detach(&mut self, drives: &[FloppyDrive; FLOPPY_DRIVE_COUNT]) {
        if self.closed.is_empty() {
            return;
        }
        let mut track_indices = BTreeMap::new();
        let mut tracks = Vec::new();
        let mut closed = Vec::with_capacity(self.closed.len());
        for &gate in &self.closed {
            let track_index = *track_indices
                .entry((gate.drive, gate.surface))
                .or_insert_with(|| {
                    let drive = usize::from(gate.drive);
                    let surface = usize::from(gate.surface);
                    // Host edits detach the batch while the original surface is still installed.
                    let mut track =
                        drives[drive].tracks().as_deref().unwrap_or_default()[surface].clone();
                    let active = &self.active[drive];
                    if active.surface == surface {
                        active.rewind(&mut track, gate.clock_hz);
                    }
                    let index = tracks.len();
                    tracks.push(track);
                    index
                });
            closed.push(DetachedGate { gate, track_index });
        }
        self.detached.0.push(DetachedBatch {
            closed,
            samples: self.samples.clone(),
            tracks,
        });
        self.closed.clear();
        self.samples.clear();
    }

    fn progress(&self) -> FloppyRecordingProgress {
        FloppyRecordingProgress {
            active: self.active.each_ref().map(OpenRecording::progress),
        }
    }

    fn restore(&mut self, progress: FloppyRecordingProgress) {
        self.detached.0.clear();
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
