//! Typed requests and replies for the Game benchmark's machine-owner operations.

use std::time::Duration;

#[derive(Debug)]
pub enum FpsCommand {
    PauseBetweenFloppyWrites,
}

#[derive(Debug)]
pub enum FpsObservation {
    MixedLoadBoot,
    Floppy,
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
