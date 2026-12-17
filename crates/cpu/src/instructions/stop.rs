//! STOP Instruction Handler
//!
//! Loads immediate operand into status register (SR) and stops processor execution:
//! - Privileged instruction (triggers Privilege Violation if in user mode).
//! - Sets `state.stopped = true`.
//! - Execution resumes on trace, interrupt, or reset.
//!
//! Timing: 4 CPU clocks (2 CCKs).

use crate::micro::common;
use crate::micro::types::MicroStep;
use crate::state::CpuState;
use crate::Cpu;
use memory_bus::BusResult;
use memory_bus::CpuBus;

// ============================================================================
// STOP #<imm> Handler
// ============================================================================

pub fn alu_stop(state: &mut CpuState, _reg_src: u8, _reg_dst: u8) {
    if !state.is_supervisor() {
        state.micro_mut().current_steps = &common::STEPS_PRIVILEGE_VIOLATION;
        state.micro_mut().micro_step = 0;
        state.micro_mut().clocks_remaining = 0;
        return;
    }
    let imm = state.prefetch();
    state.set_sr(imm);
}

pub static ALU_STOP: MicroStep = MicroStep {
    bus_fn: None,
    alu_fn: Some(alu_stop),
    base_clocks: MicroStep::CCK_CLOCKS,
};

impl Cpu {
    /// Final internal CCK: stop at the instruction after the immediate word.
    pub fn step_stop_idle(&mut self, _bus: &mut CpuBus<'_>) -> BusResult<()> {
        self.state.set_stopped(true);
        self.state.set_instruction_pc(self.state.pc());
        self.state.micro_mut().reset();
        BusResult::Ready(())
    }
}

pub static STEPS_STOP: [MicroStep; 2] = [ALU_STOP, MicroStep::cck(Cpu::step_stop_idle)];
