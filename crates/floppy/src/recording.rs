//! Changed surfaces awaiting collection and samples needed by in-memory Quick Load.

use crate::media::{empty_bits, get_bit, set_bit, TrackSpare};
use crate::{FloppyController, FloppyDrive, Track, CYLINDERS_PER_DISK, HEADS_PER_DISK};
use config::{floppy_geometry::nominal_turn_cck, FLOPPY_DRIVE_COUNT};

pub const CHANGED_TRACK_CAPACITY: usize = 30;
const TRACK_COUNT: usize = CYLINDERS_PER_DISK as usize * HEADS_PER_DISK as usize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OpenWrite {
    surface: Option<u8>,
    first_tick: u32,
    count: u32,
    changed: bool,
}

impl OpenWrite {
    fn record(&mut self, tick: u32, turn: u32) {
        if self.count == 0 {
            self.first_tick = tick;
        }
        let offset = if tick >= self.first_tick {
            tick - self.first_tick
        } else {
            turn - self.first_tick + tick
        };
        if offset == self.count {
            self.count += 1;
        }
    }

    fn tick(self, offset: u32, turn: u32) -> u32 {
        (self.first_tick + offset) % turn
    }

    fn progress(self, drive: &FloppyDrive) -> Option<OpenProgress> {
        let surface = usize::from(self.surface?);
        if self.count == 0 {
            return None;
        }
        let track = drive.tracks().as_ref()?.get(surface)?;
        let clock_hz = drive.motion.clock_hz;
        let turn = nominal_turn_cck(clock_hz);
        let mut samples = empty_bits(self.count);
        for offset in 0..self.count {
            set_bit(
                &mut samples,
                offset,
                track.pulse_at(self.tick(offset, turn), clock_hz),
            );
        }
        Some(OpenProgress {
            write: self,
            samples,
        })
    }
}

/// Samples physically reached by the currently open write on each drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FloppyRecordingProgress {
    active: [Option<OpenProgress>; FLOPPY_DRIVE_COUNT],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenProgress {
    write: OpenWrite,
    samples: Box<[u8]>,
}

impl OpenProgress {
    fn overlay(&mut self, drive: &mut FloppyDrive) -> bool {
        let Some(track) = self
            .write
            .surface
            .and_then(|surface| drive.track_data.as_mut()?.get_mut(usize::from(surface)))
        else {
            return false;
        };
        let clock_hz = drive.motion.clock_hz;
        track.prepare_for_clock(clock_hz);
        track.prepare_for_write(clock_hz);
        let mut spare = TrackSpare::default();
        spare.prepare(clock_hz, 1, 1);
        let turn = nominal_turn_cck(clock_hz);
        self.write.changed = false;
        for offset in 0..self.write.count {
            self.write.changed |= track.write_sample(
                clock_hz,
                self.write.tick(offset, turn),
                get_bit(&self.samples, offset),
                &mut spare,
            );
        }
        true
    }
}

/// One eligible live track, borrowed for the consumer to fill its own message.
#[derive(Debug)]
pub struct ChangedTrack<'a> {
    pub drive: usize,
    pub surface: usize,
    pub clock_hz: u32,
    pub track: &'a Track,
    #[cfg(feature = "test-observation")]
    pub last_write: Option<WriteSpan>,
}

/// Coordinates for the last write that changed a pending track in diagnostic builds.
#[cfg(feature = "test-observation")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteSpan {
    pub first_tick: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangedTracks {
    open: OpenWrite,
    surfaces: [u8; CHANGED_TRACK_CAPACITY],
    // A one-based slot index, with zero reserved for an absent track.
    slots: [u8; TRACK_COUNT],
    len: usize,
    #[cfg(feature = "test-observation")]
    last_writes: [Option<WriteSpan>; CHANGED_TRACK_CAPACITY],
}

impl Default for ChangedTracks {
    fn default() -> Self {
        Self {
            open: OpenWrite::default(),
            surfaces: [0; CHANGED_TRACK_CAPACITY],
            slots: [0; TRACK_COUNT],
            len: 0,
            #[cfg(feature = "test-observation")]
            last_writes: [None; CHANGED_TRACK_CAPACITY],
        }
    }
}

impl ChangedTracks {
    fn mark_changed(&mut self, drive: usize, surface: usize) {
        if self.slots[surface] != 0 {
            return;
        }
        if self.len == CHANGED_TRACK_CAPACITY {
            config::fatal_emulation_error(format_args!(
                "Floppy changed-track list overflow on DF{drive}: surface {surface} exceeds capacity {CHANGED_TRACK_CAPACITY}"
            ));
        }
        self.surfaces[self.len] = surface as u8;
        self.slots[surface] = (self.len + 1) as u8;
        #[cfg(feature = "test-observation")]
        {
            self.last_writes[self.len] = None;
        }
        self.len += 1;
    }

    fn finish(&mut self) {
        #[cfg(feature = "test-observation")]
        if let Some(surface) = self.open.surface.filter(|_| self.open.changed) {
            let slot = usize::from(self.slots[usize::from(surface)]) - 1;
            self.last_writes[slot] = Some(WriteSpan {
                first_tick: self.open.first_tick,
                count: self.open.count,
            });
        }
        self.open = OpenWrite::default();
    }

    fn has_eligible(&self) -> bool {
        self.surfaces[..self.len]
            .iter()
            .any(|&surface| Some(surface) != self.open.surface)
    }

    fn collect(
        &mut self,
        drive: usize,
        physical: &FloppyDrive,
        fill: &mut impl FnMut(ChangedTrack<'_>),
    ) {
        let mut retained = 0;
        for slot in 0..self.len {
            let surface = self.surfaces[slot];
            let index = usize::from(surface);
            if Some(surface) == self.open.surface {
                self.surfaces[retained] = surface;
                self.slots[index] = (retained + 1) as u8;
                #[cfg(feature = "test-observation")]
                {
                    self.last_writes[retained] = self.last_writes[slot];
                }
                retained += 1;
                continue;
            }
            let track = physical
                .tracks()
                .as_ref()
                .and_then(|tracks| tracks.get(index))
                .unwrap_or_else(|| {
                    config::fatal_emulation_error(format_args!(
                        "Floppy change lost its mounted track on DF{drive}, surface {surface}"
                    ))
                });
            fill(ChangedTrack {
                drive,
                surface: index,
                clock_hz: physical.motion.clock_hz,
                track,
                #[cfg(feature = "test-observation")]
                last_write: self.last_writes[slot],
            });
            self.slots[index] = 0;
        }
        self.surfaces[retained..self.len].fill(0);
        #[cfg(feature = "test-observation")]
        self.last_writes[retained..self.len].fill(None);
        self.len = retained;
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
            Self::Prepared(progress) => progress.active[drive].is_some(),
            Self::Live(observer) => {
                let pending = &observer.drives[drive];
                pending.len != 0 || pending.open.count != 0
            }
        }
    }

    pub(super) fn has_eligible(&self, drive: usize) -> bool {
        matches!(self, Self::Live(observer) if observer.drives[drive].has_eligible())
    }

    pub(super) fn pending_track_count(&self) -> Option<usize> {
        match self {
            Self::Live(observer) => Some(observer.drives.iter().map(|drive| drive.len).sum()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingObserver {
    drives: [ChangedTracks; FLOPPY_DRIVE_COUNT],
}

impl RecordingObserver {
    fn restore(&mut self, progress: FloppyRecordingProgress) {
        for (drive, saved) in progress.active.into_iter().enumerate() {
            let pending = &mut self.drives[drive];
            *pending = ChangedTracks::default();
            if let Some(saved) = saved {
                pending.open = saved.write;
                if let Some(surface) = saved.write.surface.filter(|_| saved.write.changed) {
                    pending.mark_changed(drive, usize::from(surface));
                }
            }
        }
    }

    pub(super) fn set_open_track(&mut self, drive: usize, surface: Option<usize>) {
        let pending = &mut self.drives[drive];
        let surface = surface.map(|index| index as u8);
        if pending.open.surface != surface {
            pending.finish();
            pending.open.surface = surface;
        }
    }

    pub(super) fn sample(
        &mut self,
        drive: usize,
        surface: usize,
        tick: u32,
        clock_hz: u32,
        changed: bool,
    ) {
        let pending = &mut self.drives[drive];
        pending.open.record(tick, nominal_turn_cck(clock_hz));
        if changed && !pending.open.changed {
            pending.mark_changed(drive, surface);
            pending.open.changed = true;
        }
    }
}

impl FloppyController {
    pub(super) fn start_floppy_recording_observer(&mut self) {
        if matches!(self.recording, Recording::Live(_)) {
            return;
        }
        let mut observer = Box::<RecordingObserver>::default();
        if let Recording::Prepared(progress) = core::mem::take(&mut self.recording) {
            observer.restore(*progress);
        }
        self.recording = Recording::Live(observer);
    }

    /// Keep observation enabled for the receiving session and adopt its open write.
    pub(super) fn reuse_floppy_recording_observer(&mut self, previous: &mut Self) {
        let Recording::Live(mut observer) = core::mem::take(&mut previous.recording) else {
            self.recording = Recording::Disabled;
            return;
        };
        observer.restore(self.floppy_recording_progress());
        self.recording = Recording::Live(observer);
    }

    pub(super) fn floppy_recording_progress(&self) -> FloppyRecordingProgress {
        match &self.recording {
            Recording::Live(observer) => FloppyRecordingProgress {
                active: core::array::from_fn(|i| observer.drives[i].open.progress(&self.drives[i])),
            },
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

    /// Manual slots rebuild surfaces from current files before applying the open samples.
    pub fn restore_manual_recording_progress(&mut self, mut progress: FloppyRecordingProgress) {
        for (active, drive) in progress.active.iter_mut().zip(&mut self.drives) {
            if active.as_mut().is_some_and(|open| !open.overlay(drive)) {
                *active = None;
            }
        }
        if let Some(observer) = self.recording.observer() {
            observer.restore(progress);
        } else {
            self.recording = Recording::Prepared(Box::new(progress));
        }
    }

    pub(super) fn collect_changed_tracks(&mut self, mut fill: impl FnMut(ChangedTrack<'_>)) {
        if let Some(observer) = self.recording.observer() {
            for (drive, pending) in observer.drives.iter_mut().enumerate() {
                pending.collect(drive, &self.drives[drive], &mut fill);
            }
        }
    }

    pub(super) fn discard_floppy_changes(&mut self, drive: usize) {
        match &mut self.recording {
            Recording::Live(observer) => observer.drives[drive] = ChangedTracks::default(),
            Recording::Prepared(progress) => progress.active[drive] = None,
            Recording::Disabled => {}
        }
    }

    pub(super) fn finish_floppy_recording(&mut self, drive: usize) {
        if let Some(observer) = self.recording.observer() {
            observer.drives[drive].finish();
        }
    }

    pub(super) fn finish_floppy_recordings(&mut self) {
        if let Some(observer) = self.recording.observer() {
            for pending in &mut observer.drives {
                pending.finish();
            }
        }
    }
}
