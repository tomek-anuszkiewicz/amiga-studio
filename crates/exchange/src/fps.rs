//! Typed requests, observations and shared floppy sampling for the Game benchmarks.

#[path = "../../../tests/fps/floppy_fps/benchmark/sample.rs"]
mod sample;

use crate::host_commands::HostStatus;
#[cfg(not(target_arch = "wasm32"))]
use crate::host_commands::ViewMode;
pub(crate) use sample::{observe_guest, FieldTrace};
pub use sample::{
    Guest as FloppyGuest, Observation as FloppyObservation, Sample as FloppySample,
    Sampler as FloppySampler,
};
use sample::{READ_MARKER, WRITE_MARKER};
use serde::Serialize;
use std::time::Duration;

#[derive(Debug)]
pub enum FpsCommand {
    PauseBetweenFloppyWrites,
    StartPeak(PeakWorkload),
}

#[derive(Debug)]
pub enum FpsObservation {
    MixedLoadBoot,
    Floppy,
    Peak,
}

#[derive(Debug)]
pub enum FpsValue {
    MixedLoadBoot {
        signature_matches: bool,
        fields: u32,
        work_loops: u32,
        fault: u32,
    },
    Floppy(FloppyFpsObservation),
    FloppyPauseRequested(bool),
    PeakStarted,
    Peak(Option<PeakResult>),
}

#[derive(Debug)]
pub struct FloppyFpsObservation {
    pub marker: u16,
    pub transfers: u16,
    pub fault: u16,
    pub write_idle: bool,
    pub ready: bool,
    pub observed_at: Duration,
    pub write_protected: bool,
    pub write_gate_open: bool,
    pub write_pending: bool,
}

#[derive(Debug)]
pub enum PeakWorkload {
    MixedLoad,
    Floppy(FloppyWorkload),
}

#[derive(Clone, Debug)]
pub struct PeakResult {
    pub boundaries: Vec<(u64, u64)>,
    pub floppy: Option<FloppySample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FloppyWorkload {
    Read,
    Write,
}

impl FloppyWorkload {
    pub fn marker(self) -> u16 {
        match self {
            Self::Read => READ_MARKER,
            Self::Write => WRITE_MARKER,
        }
    }
}

impl TryFrom<&str> for FloppyWorkload {
    type Error = &'static str;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            _ => Err("Floppy Game workload must be read or write"),
        }
    }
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

pub fn validate_floppy_playback(status: HostStatus) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if status.view != ViewMode::ScreenOnly || status.switch_pending {
        return Err("The session left Game view".into());
    }
    if status.shutdown || status.halted {
        return Err("Machine owner stopped unexpectedly".into());
    }
    if !status.running || !status.continuous_run || status.pause_pending {
        return Err("The Game session stopped continuous execution".into());
    }
    if status.speed != crate::MAX_SPEED {
        return Err(format!(
            "Expected Game speed {}×, observed {}×",
            crate::MAX_SPEED,
            status.speed
        ));
    }
    validate_writable_df0(status)
}
