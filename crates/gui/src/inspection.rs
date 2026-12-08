//! Prepared inspector contents, owned by the GUI and retained during continuous Run.

use crate::layout::studio::left_dock::{
    engine_status::EnginePresentation, microcode::MicrocodePresentation,
    registers::RegisterPresentation,
};
use crate::layout::studio::right_dock::{
    breakpoints_panel::BreakpointsPresentation, memory_hex::MemoryPresentation,
};
use crate::layout::studio::trace_log::TracePresentation;
use crate::layout::studio::workspace::{
    disassembly::DisassemblyPresentation, temporal_bar::TemporalPresentation,
};

#[derive(Debug, Default)]
pub struct Inspection {
    pub(crate) ready: bool,
    pub(crate) frozen: bool,
    pub(crate) registers: RegisterPresentation,
    pub(crate) engine: EnginePresentation,
    pub(crate) microcode: MicrocodePresentation,
    pub(crate) disassembly: DisassemblyPresentation,
    pub(crate) memory: MemoryPresentation,
    pub(crate) breakpoints: BreakpointsPresentation,
    pub(crate) trace: TracePresentation,
    pub(crate) temporal: TemporalPresentation,
    pub(crate) cck_label: String,
    pub(crate) instruction_label: String,
    pub(crate) halted: bool,
    pub(crate) stopped: bool,
}

impl Inspection {
    pub(crate) fn refresh_status(&mut self, session: &exchange::host_inspection::HostInspection) {
        self.cck_label = format!("CCK: {}", session.cck);
        self.instruction_label = format!("Inst: {}", session.instructions_executed);
        self.halted = session.cpu.is_halted();
        self.stopped = session.cpu.is_stopped();
    }
}
