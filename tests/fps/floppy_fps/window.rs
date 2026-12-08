//! Observe the floppy workload and complete its normal disk writes.

#[path = "benchmark/sample.rs"]
mod sample;

use super::super::check_running_game;
use super::super::progress::{
    validate_game_view, validate_running, validate_speed, Display, MEASUREMENT_SPEED,
};
use super::super::protocol::{FloppyFpsObservation, FpsCommand, FpsObservation, FpsValue};
use crate::host_commands::{HostCommand, HostObservation, HostReply, HostStatus, HostValue};
use crate::EmulatorApp;
#[cfg(not(target_arch = "wasm32"))]
use crate::ViewMode;
pub use sample::{FieldTrace, Observation, Sample, Sampler as FloppySampler};
use sample::{Guest, READ_MARKER, WRITE_MARKER};
use serde::Serialize;
use std::time::Duration;

const MEASUREMENT_TIMEOUT: Duration = Duration::from_secs(45);
const FINISH_TIMEOUT: Duration = Duration::from_secs(5);
const GAME_FPS_LIMIT: f64 = 190.0;
// Background, cockpit and title panel colors from the shared floppy fixture.
const SCENE_COLORS: [egui::Color32; 3] = [
    egui::Color32::from_rgb(0x11, 0x11, 0x22),
    egui::Color32::from_rgb(0xcc, 0xee, 0xff),
    egui::Color32::from_rgb(0x11, 0x33, 0x55),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Workload {
    Read,
    Write,
}

impl Workload {
    pub(in super::super) fn peak_sampler(self) -> FloppySampler {
        FloppySampler::new(Some(self.marker())).with_peak()
    }

    fn marker(self) -> u16 {
        match self {
            Self::Read => READ_MARKER,
            Self::Write => WRITE_MARKER,
        }
    }
}

impl TryFrom<&str> for Workload {
    type Error = &'static str;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            _ => Err("Floppy Game workload must be read or write"),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl TryFrom<&std::ffi::OsStr> for Workload {
    type Error = &'static str;

    fn try_from(value: &std::ffi::OsStr) -> Result<Self, Self::Error> {
        value
            .to_str()
            .and_then(|value| Self::try_from(value).ok())
            .ok_or("AMIGA_FLOPPY_FPS must be read or write")
    }
}

pub fn observe_floppy_guest(memory: &physical_memory::PhysicalMemory) -> Guest {
    sample::observe_guest(|address| memory.read_chip_word_debug(address))
}

pub fn floppy_write_idle(guest: Guest) -> Result<bool, String> {
    if guest.marker != WRITE_MARKER || guest.fault != 0 || guest.transfers == 0 {
        return Err("The floppy write guest lost its progress before pausing".into());
    }
    Ok(guest.write_idle)
}

pub fn validate_writable_df0(status: HostStatus) -> Result<(), String> {
    let df0 = status.drives[0];
    if df0.write_failed {
        return Err("Game could not save a completed write to DF0".into());
    }
    if !df0.connected || !df0.inserted || df0.read_only || !df0.write_access {
        return Err("The floppy Game benchmark requires its writable disk in DF0".into());
    }
    Ok(())
}

pub fn stopped_floppy_flushed(
    expected_marker: u16,
    observation: &FloppyFpsObservation,
) -> Result<bool, String> {
    if observation.marker != expected_marker || observation.write_gate_open {
        return Err(
            "Game paused outside the expected floppy workload or with an open write gate".into(),
        );
    }
    Ok(!observation.write_pending)
}

pub fn validate_floppy_playback(status: HostStatus) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if status.view != ViewMode::ScreenOnly || status.switch_pending {
        return Err("The session left Game view".into());
    }
    validate_running(status)?;
    validate_speed(status.speed, MEASUREMENT_SPEED)?;
    validate_writable_df0(status)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Sampling,
    SeekingPause,
    Pausing,
    VerifyingStopped,
    Finished,
}

#[derive(Debug)]
pub(in super::super) struct Run {
    workload: Workload,
    launched_at: Duration,
    finish_started_at: Option<Duration>,
    phase: Phase,
    sampler: FloppySampler,
    peak: bool,
    peak_started: bool,
    field_boundaries_ns: Option<Vec<(u64, u64)>>,
    sample: Option<Sample>,
    disk: Option<String>,
    scene_marker_field: Option<u64>,
    scene_field: Option<u64>,
}

impl Run {
    pub(in super::super) fn new(workload: Workload, now: Duration, peak: bool) -> Self {
        Self {
            workload,
            launched_at: now,
            finish_started_at: None,
            phase: Phase::Sampling,
            sampler: FloppySampler::new(Some(workload.marker())),
            peak,
            peak_started: false,
            field_boundaries_ns: None,
            sample: None,
            disk: None,
            scene_marker_field: None,
            scene_field: None,
        }
    }

    pub(in super::super) fn sampling(&self) -> bool {
        self.phase == Phase::Sampling
    }

    #[cfg(target_arch = "wasm32")]
    pub(in super::super) fn timing(&self) -> bool {
        self.peak_started && self.sample.is_none()
    }

    pub(in super::super) fn set_disk(&mut self, disk: &str) {
        self.disk = Some(disk.to_owned());
    }

    pub(in super::super) fn finished(&self) -> bool {
        self.phase == Phase::Finished
    }

    pub(in super::super) fn check_startup_timeout(&self, now: Duration) -> Result<(), String> {
        if self.sample.is_none() && now.saturating_sub(self.launched_at) >= MEASUREMENT_TIMEOUT {
            return Err(
                "Timed out waiting for fullscreen Game, the floppy scene or its timed sample"
                    .into(),
            );
        }
        Ok(())
    }

    pub(in super::super) fn advance(
        &mut self,
        app: &EmulatorApp,
        reply_pending: bool,
        now: Duration,
    ) -> Result<Option<HostCommand>, String> {
        let status = app.host.status;
        #[cfg(not(target_arch = "wasm32"))]
        let unrelated_player_operation =
            app.player.busy && !app.host.library_autosave_is_only_player_operation();
        #[cfg(target_arch = "wasm32")]
        let unrelated_player_operation = app.player.busy && !app.player.package_autosave_pending();
        if app.player.mounted[0] != self.disk || unrelated_player_operation {
            return Err(
                "The floppy Game ADF changed or a player operation interrupted the workload".into(),
            );
        }
        validate_writable_df0(status)?;
        validate_speed(status.speed, MEASUREMENT_SPEED)?;
        let game_visible = app.player.screen == crate::player::PlayerScreen::Session;
        #[cfg(not(target_arch = "wasm32"))]
        let game_visible = game_visible
            && status.view == ViewMode::ScreenOnly
            && app.view_mode == ViewMode::ScreenOnly
            && !status.switch_pending;
        validate_game_view(game_visible, false)?;
        if self
            .finish_started_at
            .is_some_and(|at| now.saturating_sub(at) >= FINISH_TIMEOUT)
        {
            return Err(
                "Timed out waiting for Game to pause and save completed floppy writes".into(),
            );
        }
        if self.phase == Phase::Sampling || self.phase == Phase::SeekingPause {
            check_running_game(app)?;
        }
        if reply_pending {
            return Ok(None);
        }

        let observe = HostCommand::Observe(HostObservation::Fps(FpsObservation::Floppy));
        let command = match self.phase {
            Phase::Sampling => {
                self.confirm_scene(app);
                if let Some(sample) = &self.sample {
                    if !app.host.presented.is_some_and(|frame| {
                        frame.generation == status.generation
                            && frame.field_number > sample.start.field
                    }) {
                        return Err(
                            "Game did not present a new picture during the floppy sample".into(),
                        );
                    }
                    self.finish_started_at = Some(now);
                    self.phase = Phase::SeekingPause;
                    eprintln!("Game floppy sample recorded. Waiting for the field pause.");
                    return Ok(Some(self.request_pause()));
                }
                if self.peak && self.scene_field.is_some() {
                    if self.peak_started {
                        Some(HostCommand::Observe(HostObservation::Fps(
                            FpsObservation::Peak,
                        )))
                    } else {
                        Some(HostCommand::Fps(FpsCommand::StartPeak(
                            super::super::PeakWorkload::Floppy(self.workload),
                        )))
                    }
                } else {
                    Some(observe)
                }
            }
            Phase::SeekingPause => Some(self.request_pause()),
            Phase::Pausing if !status.running && app.host.can_edit() => {
                self.phase = Phase::VerifyingStopped;
                Some(observe)
            }
            Phase::VerifyingStopped => Some(observe),
            _ => None,
        };
        Ok(command)
    }

    fn request_pause(&mut self) -> HostCommand {
        match self.workload {
            Workload::Read => {
                self.phase = Phase::Pausing;
                HostCommand::Pause
            }
            Workload::Write => HostCommand::Fps(FpsCommand::PauseBetweenFloppyWrites),
        }
    }

    pub(in super::super) fn record_reply(&mut self, reply: HostReply) -> Result<(), String> {
        let status = reply.status;
        validate_writable_df0(status)?;
        match (self.phase, reply.value?) {
            (Phase::Sampling, HostValue::Fps(FpsValue::Floppy(observation))) => {
                validate_floppy_playback(status)?;
                self.observe_sample(status.field_number, observation)?;
            }
            (Phase::Sampling, HostValue::Fps(FpsValue::PeakStarted)) if self.peak => {
                validate_floppy_playback(status)?;
                self.peak_started = true;
            }
            (Phase::Sampling, HostValue::Fps(FpsValue::Peak(result))) if self.peak => {
                validate_floppy_playback(status)?;
                if let Some(result) = result {
                    self.sample = Some(result.floppy.ok_or("Missing peak floppy sample")?);
                    self.field_boundaries_ns = Some(result.boundaries);
                }
            }
            (Phase::SeekingPause, HostValue::Fps(FpsValue::FloppyPauseRequested(requested))) => {
                if requested {
                    self.phase = Phase::Pausing;
                } else {
                    validate_floppy_playback(status)?;
                }
            }
            (Phase::Pausing, HostValue::Done) if self.workload == Workload::Read => {}
            (Phase::VerifyingStopped, HostValue::Fps(FpsValue::Floppy(observation)))
                if !status.running =>
            {
                self.check_guest(&observation)?;
                if stopped_floppy_flushed(self.workload.marker(), &observation)? {
                    self.phase = Phase::Finished;
                }
            }
            _ => return Err("Unexpected floppy Game benchmark reply".into()),
        }
        Ok(())
    }

    fn check_guest(&self, observation: &FloppyFpsObservation) -> Result<(), String> {
        if observation.write_protected {
            return Err("DF0 remained physically write protected".into());
        }
        if observation.marker == self.workload.marker() && observation.fault != 0 {
            return Err(format!(
                "The floppy guest reported fault {:#06x}",
                observation.fault
            ));
        }
        Ok(())
    }

    fn observe_sample(
        &mut self,
        field: u64,
        observation: FloppyFpsObservation,
    ) -> Result<(), String> {
        self.check_guest(&observation)?;
        if observation.marker == self.workload.marker() {
            self.scene_marker_field.get_or_insert(field);
        }
        if self.peak || self.scene_field.is_none() {
            return Ok(());
        }
        let point = Observation {
            field,
            guest: Guest {
                marker: observation.marker,
                transfers: observation.transfers,
                fault: observation.fault,
                write_idle: observation.write_idle,
            },
            ready: observation.ready,
        };
        let sampling_started = self.sampler.sampling_started();
        if let Some(sample) = self.sampler.observe(observation.observed_at, point)? {
            self.sample = Some(sample);
            if sample.fps >= GAME_FPS_LIMIT {
                return Err(format!(
                    "Game measured {:.3} FPS, at or above the 190 FPS limit",
                    sample.fps
                ));
            }
        } else if !sampling_started && self.sampler.sampling_started() {
            eprintln!("Game reached 4x with floppy transfers active. Sampling for four seconds.");
        }
        Ok(())
    }

    fn confirm_scene(&mut self, app: &EmulatorApp) {
        if self.scene_field.is_some() {
            return;
        }
        let (Some(marker_field), Some(frame)) = (self.scene_marker_field, &app.latest_video) else {
            return;
        };
        if app.host.presented != Some(frame.info)
            || frame.info.field_number <= marker_field
            || !frame.info.complete
            || frame.info.interlaced
        {
            return;
        }
        let egui::ImageData::Color(image) = &frame.image;
        if SCENE_COLORS
            .iter()
            .all(|color| image.pixels().contains(color))
        {
            self.scene_field = Some(frame.info.field_number);
            eprintln!("Game presented the floppy scene. Waiting for READY and transfer progress.");
        }
    }

    pub(in super::super) fn report(
        &self,
        error: Option<String>,
        generation: Option<u64>,
        renderer: &str,
        display: Option<&Display>,
    ) -> serde_json::Value {
        serde_json::json!({
            "error": error,
            "generation": generation,
            "workload": self.workload,
            "sample": self.sample,
            "field_boundaries_ns": self.field_boundaries_ns,
            "renderer": renderer,
            "display": display,
            "fullscreen": error.is_none(),
            "scene_field": self.scene_field,
            "write_flushed": self.workload == Workload::Write && self.finished(),
        })
    }
}
