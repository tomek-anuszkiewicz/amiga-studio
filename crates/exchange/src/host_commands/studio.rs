//! Native command protocol, including stopped-machine inspection and view switching.

use crate::host_inspection::{BreakpointManager, CpuInspection, HostInspection};
use serde::{Deserialize, Serialize};

pub const MAX_INSPECTION_BYTES: usize = 4096;

/// Presentation and execution mode shared by the app and machine owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ViewMode {
    #[default]
    Developer,
    ScreenOnly,
}

/// CPU register selected by a host edit command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditRegister {
    D(usize),
    A(usize),
    PC,
    SR,
    USP,
    SSP,
}

#[derive(Debug)]
pub enum HistoryCommand {
    Backward,
    Forward,
    BackwardField,
    ForwardField,
    Live,
    Index(usize),
    Cck(u64),
    ToggleRecording,
    Capacity(usize),
}

/// Commands that require the current Developer Studio view.
#[derive(Debug)]
pub enum StudioCommand {
    StepInstruction,
    StepCck,
    StepField,
    StepLine,
    ReadCpu,
    Inspect,
    History(HistoryCommand),
    ClearTrace,
    SetBreakpoints(BreakpointManager),
    SetMemoryBase(u32),
    ToggleStatusFlag(u16),
    ReadMemory {
        address: u32,
        length: usize,
    },
    WriteMemory {
        address: u32,
        bytes: Vec<u8>,
        restart_instruction: bool,
    },
    SetRegister {
        register: EditRegister,
        value: u32,
    },
}

/// Inspection data prepared by the machine owner for Developer Studio.
#[derive(Debug)]
pub enum StudioValue {
    Cpu(Box<CpuInspection>),
    Memory { address: u32, bytes: Vec<u8> },
    Inspection(Box<HostInspection>),
}
