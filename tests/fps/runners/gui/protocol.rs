//! Typed requests and replies for the Game benchmark's machine-owner operations.

use super::floppy_window::{Sample, Workload};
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
    Floppy(Workload),
}

#[derive(Clone, Debug)]
pub struct PeakResult {
    pub boundaries: Vec<(u64, u64)>,
    pub floppy: Option<Sample>,
}
