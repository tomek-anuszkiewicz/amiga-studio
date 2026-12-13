//! Immutable track versions and visited positions from physical write gates.

use std::{collections::BTreeMap, sync::OnceLock};

use crate::media::{empty_bits, get_bit, nominal_turn_cck, packed_bytes, set_bit, TrackSpare};
use crate::{FloppyController, FloppyDrive, Track, HEADS_PER_DISK};
use config::FLOPPY_DRIVE_COUNT;

// Size the recording and physical reserves for two fields of up to 72,000 CCK each.
pub(super) const WRITE_RESERVATION_CCKS: u32 = 2 * 72_000;
pub(super) const GATE_CAPACITY: usize = FLOPPY_DRIVE_COUNT * (WRITE_RESERVATION_CCKS as usize + 1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Visited {
    first_tick: u32,
    count: u32,
    surface: u8,
    normalized: bool,
    had_exceptions: bool,
}

impl Visited {
    fn offset(self, tick: u32, turn: u32) -> u32 {
        if tick >= self.first_tick {
            tick - self.first_tick
        } else {
            turn - self.first_tick + tick
        }
    }

    fn tick(self, offset: u32, turn: u32) -> u32 {
        (self.first_tick + offset) % turn
    }

    fn rewind(self, track: &mut Track, turn: u32, before: &[u8]) {
        for offset in 0..self.count {
            track.replay_sample(self.tick(offset, turn), get_bit(before, offset));
        }
        if !self.had_exceptions {
            track.remove_exceptions();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenRecording {
    span: Visited,
    before: Box<[u8]>,
}

impl OpenRecording {
    fn new(turn: u32) -> Self {
        Self {
            span: Visited::default(),
            before: empty_bits(turn),
        }
    }

    fn record(&mut self, surface: usize, hz: u32, tick: u32, track: &Track, normalized: bool) {
        if self.span.count == 0 {
            self.span = Visited {
                surface: surface as u8,
                first_tick: tick,
                count: 0,
                normalized,
                had_exceptions: track.has_exceptions(),
            };
        }
        let offset = self.span.offset(tick, nominal_turn_cck(hz));
        if offset == self.span.count {
            self.span.count += 1;
            set_bit(&mut self.before, offset, track.pulse_at(tick, hz));
        }
    }

    fn progress(&self, drive: &FloppyDrive) -> Option<OpenProgress> {
        if self.span.count == 0 {
            return None;
        }
        let track = drive
            .tracks()
            .as_ref()?
            .get(usize::from(self.span.surface))?;
        let clock_hz = drive.motion.clock_hz;
        let turn = nominal_turn_cck(clock_hz);
        let mut after = empty_bits(self.span.count);
        for offset in 0..self.span.count {
            set_bit(
                &mut after,
                offset,
                track.pulse_at(self.span.tick(offset, turn), clock_hz),
            );
        }
        Some(OpenProgress {
            span: self.span,
            before: Box::from(&self.before[..packed_bytes(self.span.count)]),
            after,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenProgress {
    span: Visited,
    before: Box<[u8]>,
    after: Box<[u8]>,
}

impl OpenProgress {
    fn rebase(&mut self, track: &mut Track, clock_hz: u32) {
        track.prepare_for_clock(clock_hz);
        let mut spare = TrackSpare::default();
        spare.prepare(clock_hz, 1);
        self.span.normalized |= track.normalize(clock_hz, &mut spare);
        self.span.had_exceptions = track.has_exceptions();
        let turn = nominal_turn_cck(clock_hz);
        for offset in 0..self.span.count {
            let tick = self.span.tick(offset, turn);
            set_bit(&mut self.before, offset, track.pulse_at(tick, clock_hz));
            track.write_sample(tick, get_bit(&self.after, offset), &mut spare);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClosedGate {
    span: Visited,
    drive: u8,
    has_exceptions: bool,
}

/// A full surface at gate closure and the first value at each visited position.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CompletedTrack {
    gate: ClosedGate,
    clock_hz: u32,
    before: Box<[u8]>,
    after: Track,
}

impl CompletedTrack {
    fn sample(&self, offset: u32) -> (bool, bool) {
        let turn = nominal_turn_cck(self.clock_hz);
        let tick = self.gate.span.tick(offset, turn);
        (
            get_bit(&self.before, offset),
            self.after.pulse_at(tick, self.clock_hz),
        )
    }
}

/// The magnetic surface and the samples written while one gate was open.
#[derive(Debug)]
pub struct MagneticRecording<'a> {
    gate: ClosedGate,
    clock_hz: u32,
    before: &'a [u8],
    after: &'a Track,
    before_track: Option<Track>,
}

impl MagneticRecording<'_> {
    pub fn drive(&self) -> usize {
        usize::from(self.gate.drive)
    }

    pub fn surface(&self) -> usize {
        usize::from(self.gate.span.surface)
    }

    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    pub fn first_tick(&self) -> u32 {
        self.gate.span.first_tick
    }

    pub fn count(&self) -> u32 {
        self.gate.span.count
    }

    /// The first pre-write and latest post-write pulse at a visited offset.
    pub fn sample(&self, offset: u32) -> (bool, bool) {
        let tick = self.gate.span.tick(offset, nominal_turn_cck(self.clock_hz));
        (
            get_bit(self.before, offset),
            self.after.pulse_at(tick, self.clock_hz),
        )
    }

    pub fn normalized(&self) -> bool {
        self.gate.span.normalized
    }

    fn snapshot(&self) -> Option<MagneticTrackSnapshot> {
        let changed = self.normalized()
            || (0..self.count()).any(|offset| {
                let (before, after) = self.sample(offset);
                before != after
            });
        changed.then(|| MagneticTrackSnapshot {
            completed: CompletedTrack {
                gate: self.gate,
                clock_hz: self.clock_hz,
                before: Box::from(self.before),
                after: self.after.clone(),
            },
            impulses: OnceLock::new(),
        })
    }

    /// The entire surface when the gate closed, including neighboring pulses.
    pub fn track(&self) -> &Track {
        self.after
    }

    /// Reconstruct the track immediately before the first sample, after any normalization.
    pub fn track_before(&mut self) -> &Track {
        self.before_track.get_or_insert_with(|| {
            let mut track = self.after.clone();
            self.gate
                .span
                .rewind(&mut track, nominal_turn_cck(self.clock_hz), self.before);
            track
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DetachedGate {
    gate: ClosedGate,
    track_index: usize,
}

/// A copy of each touched surface before its earliest closure, plus its changes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DetachedBatch {
    clock_hz: u32,
    closed: Vec<DetachedGate>,
    tracks: Vec<Track>,
    before: Box<[u8]>,
    after: Box<[u8]>,
}

/// Closed versions detached from the drive's reusable reservation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MagneticRecordings(Vec<DetachedBatch>);

/// One changed surface and its exact timing and observations at gate closure.
#[derive(Clone, Debug)]
pub struct MagneticTrackSnapshot {
    completed: CompletedTrack,
    impulses: OnceLock<Vec<u32>>,
}

impl PartialEq for MagneticTrackSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.completed == other.completed
    }
}

impl Eq for MagneticTrackSnapshot {}

impl MagneticTrackSnapshot {
    pub fn drive(&self) -> usize {
        usize::from(self.completed.gate.drive)
    }

    pub fn surface(&self) -> usize {
        usize::from(self.completed.gate.span.surface)
    }

    pub fn clock_hz(&self) -> u32 {
        self.completed.clock_hz
    }

    pub fn track(&self) -> &Track {
        &self.completed.after
    }

    pub fn first_tick(&self) -> u32 {
        self.completed.gate.span.first_tick
    }

    pub fn count(&self) -> u32 {
        self.completed.gate.span.count
    }

    pub fn normalized(&self) -> bool {
        self.completed.gate.span.normalized
    }

    pub fn sample(&self, offset: u32) -> (bool, bool) {
        self.completed.sample(offset)
    }

    /// Compatibility for existing consumers of ordered angular positions.
    pub fn impulse_positions(&self) -> &[u32] {
        self.impulses
            .get_or_init(|| self.track().impulse_positions(self.clock_hz()))
    }
}

impl MagneticRecordings {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Collect every changed surface version, in order of physical gate closure.
    pub fn into_snapshots(self) -> Vec<MagneticTrackSnapshot> {
        let mut snapshots = Vec::new();
        self.visit(|recording| snapshots.extend(recording.snapshot()));
        snapshots
    }

    /// Visit each version in the order the gates closed.
    pub fn map<T>(&self, mut inspect: impl FnMut(&mut MagneticRecording<'_>) -> T) -> Vec<T> {
        let mut results = Vec::new();
        self.clone()
            .visit(|recording| results.push(inspect(recording)));
        results
    }

    fn visit(self, mut inspect: impl FnMut(&mut MagneticRecording<'_>)) {
        for mut batch in self.0 {
            let turn = nominal_turn_cck(batch.clock_hz);
            let mut start = 0;
            for DetachedGate { gate, track_index } in batch.closed {
                let end = start + packed_bytes(gate.span.count);
                let track = &mut batch.tracks[track_index];
                if gate.has_exceptions {
                    track.ensure_exceptions();
                }
                let after = &batch.after[start..end];
                for offset in 0..gate.span.count {
                    track.replay_sample(gate.span.tick(offset, turn), get_bit(after, offset));
                }
                inspect(&mut MagneticRecording {
                    gate,
                    clock_hz: batch.clock_hz,
                    before: &batch.before[start..end],
                    after: track,
                    before_track: None,
                });
                start = end;
            }
        }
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
                    .is_some_and(|open| open.span.count != 0)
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
    clock_hz: u32,
    active: [OpenRecording; FLOPPY_DRIVE_COUNT],
    closed: Vec<ClosedGate>,
    before: Vec<u8>,
    detached: MagneticRecordings,
}

/// Occupied observations and capacity reserved outside emulated clocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordingStorage {
    pub gates: usize,
    pub gate_capacity: usize,
    pub sample_bytes: usize,
    pub sample_capacity: usize,
    pub active_capacity_bytes: usize,
}

impl RecordingObserver {
    pub(super) fn storage(&self) -> RecordingStorage {
        let turn = nominal_turn_cck(self.clock_hz);
        RecordingStorage {
            gates: self.closed.len(),
            gate_capacity: self.closed.capacity(),
            sample_bytes: self.before.len(),
            sample_capacity: self.before.capacity(),
            active_capacity_bytes: FLOPPY_DRIVE_COUNT * packed_bytes(turn),
        }
    }
}

/// Only the sample intervals physically reached by currently open write gates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FloppyRecordingProgress {
    active: [Option<OpenProgress>; FLOPPY_DRIVE_COUNT],
}

impl FloppyController {
    pub(super) fn start_floppy_recording_observer(&mut self, gate_capacity: usize) {
        let mut observer = Box::new(RecordingObserver::new(
            self.drives[0].motion.clock_hz,
            gate_capacity,
        ));
        if let Recording::Prepared(progress) = core::mem::take(&mut self.recording) {
            observer.restore(*progress);
        }
        self.recording = Recording::Live(observer);
    }

    /// Move the running session's reservation into its replacement after a load.
    pub(super) fn reuse_floppy_recording_observer(&mut self, previous: &mut Self) {
        previous.detach_closed_recordings();
        let Recording::Live(mut observer) = core::mem::take(&mut previous.recording) else {
            self.recording = Recording::Disabled;
            return;
        };
        let progress = self.floppy_recording_progress();
        self.detach_closed_recordings();
        if let Recording::Live(mut incoming) = core::mem::take(&mut self.recording) {
            observer.detached.0.append(&mut incoming.detached.0);
        }
        let clock_hz = self.drives[0].motion.clock_hz;
        if observer.clock_hz != clock_hz {
            let mut replacement = RecordingObserver::new(clock_hz, observer.closed.capacity());
            replacement.detached = core::mem::take(&mut observer.detached);
            *observer = replacement;
        }
        observer.restore(progress);
        self.recording = Recording::Live(observer);
    }

    pub(super) fn floppy_recording_progress(&self) -> FloppyRecordingProgress {
        match &self.recording {
            Recording::Live(observer) => FloppyRecordingProgress {
                active: core::array::from_fn(|i| observer.active[i].progress(&self.drives[i])),
            },
            Recording::Prepared(progress) => (**progress).clone(),
            Recording::Disabled => FloppyRecordingProgress::default(),
        }
    }

    /// A full snapshot already contains the magnetic changes made before capture.
    pub(super) fn restore_floppy_recording_progress(&mut self, progress: FloppyRecordingProgress) {
        if let Some(observer) = self.recording.observer() {
            observer.closed.clear();
            observer.before.clear();
            observer.detached.0.clear();
            observer.restore(progress);
        }
    }

    /// Manual slots rebuild surfaces from current files before applying this span.
    pub fn restore_manual_recording_progress(&mut self, mut progress: FloppyRecordingProgress) {
        self.detach_closed_recordings();
        for (active, drive) in progress.active.iter_mut().zip(&mut self.drives) {
            if let Some(open) = active {
                if let Some(track) = drive
                    .track_data
                    .as_mut()
                    .and_then(|tracks| tracks.get_mut(usize::from(open.span.surface)))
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
            core::mem::take(&mut observer.detached)
        } else {
            MagneticRecordings::default()
        }
    }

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
    fn new(clock_hz: u32, gate_capacity: usize) -> Self {
        let turn = nominal_turn_cck(clock_hz);
        // A carried gate can use a full turn. Each new position adds at most one
        // byte, even when every accepted sample is in its own gate.
        let sample_capacity = FLOPPY_DRIVE_COUNT * packed_bytes(turn)
            + gate_capacity.saturating_sub(FLOPPY_DRIVE_COUNT);
        Self {
            clock_hz,
            active: core::array::from_fn(|_| OpenRecording::new(turn)),
            closed: Vec::with_capacity(gate_capacity),
            before: Vec::with_capacity(sample_capacity),
            detached: MagneticRecordings::default(),
        }
    }

    fn detach(&mut self, drives: &[FloppyDrive; FLOPPY_DRIVE_COUNT]) {
        if self.closed.is_empty() {
            return;
        }
        let turn = nominal_turn_cck(self.clock_hz);
        let mut track_indices = BTreeMap::new();
        let mut tracks = Vec::new();
        let mut closed = Vec::with_capacity(self.closed.len());
        let mut after = vec![0; self.before.len()].into_boxed_slice();
        let mut end = self.before.len();
        for gate in self.closed.drain(..).rev() {
            let track_index = *track_indices
                .entry((gate.drive, gate.span.surface))
                .or_insert_with(|| {
                    let drive = usize::from(gate.drive);
                    let surface = usize::from(gate.span.surface);
                    let mut track = drives[drive]
                        .tracks()
                        .as_ref()
                        .and_then(|tracks| tracks.get(surface))
                        .cloned()
                        .unwrap_or_else(|| {
                            config::fatal_emulation_error(format_args!(
                        "Floppy recording lost its mounted track on DF{drive}, surface {surface}"
                    ))
                        });
                    let active = &self.active[drive];
                    if active.span.count != 0 && active.span.surface == gate.span.surface {
                        active.span.rewind(&mut track, turn, &active.before);
                    }
                    let index = tracks.len();
                    tracks.push(track);
                    index
                });
            let start = end - packed_bytes(gate.span.count);
            let track = &mut tracks[track_index];
            for offset in 0..gate.span.count {
                let tick = gate.span.tick(offset, turn);
                set_bit(
                    &mut after[start..end],
                    offset,
                    track.pulse_at(tick, self.clock_hz),
                );
                track.replay_sample(tick, get_bit(&self.before[start..end], offset));
            }
            if !gate.span.had_exceptions {
                track.remove_exceptions();
            }
            closed.push(DetachedGate { gate, track_index });
            end = start;
        }
        closed.reverse();
        self.detached.0.push(DetachedBatch {
            clock_hz: self.clock_hz,
            closed,
            tracks,
            before: Box::from(self.before.as_slice()),
            after,
        });
        self.before.clear();
    }

    fn restore(&mut self, progress: FloppyRecordingProgress) {
        for (open, saved) in self.active.iter_mut().zip(progress.active) {
            open.span = Visited::default();
            if let Some(saved) = saved {
                open.span = saved.span;
                open.before[..saved.before.len()].copy_from_slice(&saved.before);
            }
        }
    }

    pub(super) fn sample(
        &mut self,
        drive: usize,
        surface: usize,
        tick: u32,
        track: &Track,
        normalized: bool,
    ) {
        self.active[drive].record(surface, self.clock_hz, tick, track, normalized);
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
        if open.span.count != 0 && (!writing || usize::from(open.span.surface) != surface) {
            self.finish(index, drive);
        }
    }

    fn finish(&mut self, index: usize, drive: &FloppyDrive) {
        let open = &mut self.active[index];
        if open.span.count == 0 {
            return;
        }
        let track = drive
            .tracks()
            .as_ref()
            .and_then(|tracks| tracks.get(usize::from(open.span.surface)));
        if let Some(track) = track {
            let bytes = packed_bytes(open.span.count);
            if self.closed.len() == self.closed.capacity()
                || bytes > self.before.capacity() - self.before.len()
            {
                config::fatal_emulation_error(format_args!(
                    "Floppy recording queue overflow on DF{index}: {} of {} gates, {} of {} sample bytes, next gate needs {bytes} bytes",
                    self.closed.len(), self.closed.capacity(), self.before.len(), self.before.capacity(),
                ));
            }
            self.before.extend_from_slice(&open.before[..bytes]);
            self.closed.push(ClosedGate {
                span: open.span,
                drive: index as u8,
                has_exceptions: track.has_exceptions(),
            });
        }
        open.span.count = 0;
    }
}

impl Clone for RecordingObserver {
    fn clone(&self) -> Self {
        let mut closed = Vec::with_capacity(self.closed.capacity());
        closed.extend_from_slice(&self.closed);
        let mut before = Vec::with_capacity(self.before.capacity());
        before.extend_from_slice(&self.before);
        Self {
            clock_hz: self.clock_hz,
            active: self.active.clone(),
            closed,
            before,
            detached: self.detached.clone(),
        }
    }
}
