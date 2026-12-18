//! Capture the guest's field bracket and the real recording handoff for GAME-FLOPPY-01.

use super::MachineOwner;
use crate::commands::{CompletedTrack, HostStatus};
use machine_loop::floppy::ChangedTrack;
use serde::Serialize;

const WAITING: u32 = 0x51;
const DONE: u32 = 0x53;
// Retain one extra record so the test detects unexpected deliveries.
const TRACK_LIMIT: usize = 3;

#[derive(Debug, Default, Serialize)]
pub(super) struct Observation {
    latest: Option<Field>,
    previous: Option<Field>,
    target: Option<Field>,
    #[serde(skip)]
    collecting_target: bool,
    early_collection: bool,
    interrupted: bool,
    gates: Vec<Gate>,
    ready: Vec<Track>,
    enqueued: Vec<Enqueue>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Field {
    #[serde(flatten)]
    execution: Execution,
    phase: u32,
    interlaced: bool,
    gate_open: bool,
    pending_tracks: Option<usize>,
    pending: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Execution {
    field: u64,
    cck: u64,
    generation: u64,
    running: bool,
    game: bool,
}

impl From<HostStatus> for Execution {
    fn from(status: HostStatus) -> Self {
        Self {
            field: status.field_number,
            cck: status.cck,
            generation: status.generation,
            running: status.running && status.gameplay_enabled(),
            #[cfg(not(target_arch = "wasm32"))]
            game: status.view == crate::commands::ViewMode::ScreenOnly,
            #[cfg(target_arch = "wasm32")]
            game: true,
        }
    }
}

#[derive(Debug, Serialize)]
struct Gate {
    drive: usize,
    surface: usize,
    first_tick: u32,
    ticks: u32,
}

#[derive(Debug, Serialize)]
struct Track {
    drive: usize,
    surface: usize,
    mount_id: u64,
    binding: Option<u64>,
    sequence: u64,
    disk_id: String,
}

impl From<&CompletedTrack> for Track {
    fn from(track: &CompletedTrack) -> Self {
        Self {
            drive: track.drive(),
            surface: track.surface(),
            mount_id: track.mount_id(),
            binding: track.binding().map(|binding| binding.0),
            sequence: track.sequence(),
            disk_id: track.disk_id().to_owned(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Enqueue {
    #[serde(flatten)]
    execution: Execution,
    track: Track,
}

impl Observation {
    pub(super) fn stage(&mut self, changed: &ChangedTrack<'_>) {
        if self.collecting_target && self.gates.len() < TRACK_LIMIT {
            if let Some(span) = changed.last_write {
                self.gates.push(Gate {
                    drive: changed.drive,
                    surface: changed.surface,
                    first_tick: span.first_tick,
                    ticks: span.count,
                });
            }
        } else if self.target.is_none() {
            self.early_collection = true;
        }
    }

    pub(super) fn released(&mut self, ready: &[CompletedTrack]) {
        if self.collecting_target {
            self.collecting_target = false;
            self.ready
                .extend(ready.iter().take(TRACK_LIMIT).map(Track::from));
        }
    }
}

impl MachineOwner {
    pub(crate) fn start_floppy_frame_observation(&mut self) {
        self.floppy_frame_observation = Some(Observation::default());
    }

    pub(crate) fn observe_floppy_frame(&self) -> Result<String, String> {
        let observation = self
            .floppy_frame_observation
            .as_ref()
            .ok_or("Floppy frame observation has not started")?;
        serde_json::to_string(observation).map_err(|error| error.to_string())
    }

    pub(super) fn observe_floppy_field(&mut self, interlaced: bool) {
        if self
            .floppy_frame_observation
            .as_ref()
            .is_none_or(|capture| capture.target.is_some())
        {
            return;
        }
        let floppy = &self.machine.floppy;
        let field = Field {
            execution: self.status().into(),
            phase: self.machine.cpu.state.d_long(2),
            interlaced,
            gate_open: !floppy.pins.write_enable_high,
            pending_tracks: floppy.pending_track_count(),
            pending: self.has_floppy_recording_work()
                || (0..config::FLOPPY_DRIVE_COUNT).any(|drive| floppy.recording_pending(drive)),
        };
        if let Some(capture) = &mut self.floppy_frame_observation {
            if field.phase == DONE {
                capture.previous = capture.latest;
                capture.target = Some(field);
                capture.collecting_target = true;
            }
            capture.latest = Some(field);
        }
    }

    pub(crate) fn observe_floppy_frame_continuity(&mut self, status: HostStatus) {
        let Some(capture) = &mut self.floppy_frame_observation else {
            return;
        };
        if let Some(field) = capture
            .target
            .or(capture.latest.filter(|field| field.phase == WAITING))
        {
            let execution = Execution::from(status);
            capture.interrupted |= !execution.running
                || !execution.game
                || execution.generation != field.execution.generation;
        }
    }

    pub(crate) fn observe_floppy_frame_enqueue(
        &mut self,
        status: HostStatus,
        track: &CompletedTrack,
    ) {
        if let Some(capture) = &mut self.floppy_frame_observation {
            if capture.enqueued.len() < TRACK_LIMIT {
                capture.enqueued.push(Enqueue {
                    execution: status.into(),
                    track: track.into(),
                });
            }
        }
    }
}
