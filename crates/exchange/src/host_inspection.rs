//! Coherent, owned inspector data transferred only at stopped machine boundaries.

use std::fmt;

use cpu::CpuState;
use debugger::studio::Studio;
use machine_loop::A500Machine;
use physical_memory::PhysicalMemory;

pub const REGISTER_COUNT: usize = cpu::state::REGISTER_COUNT;
pub const REGISTER_STACK_POINTER: usize = cpu::state::REGISTER_STACK_POINTER;
pub const MASK_SR_INTERRUPT_LEVEL: u16 = cpu::state::MASK_SR_INTERRUPT_LEVEL;
pub const BIT_CCR_X: u16 = cpu::BIT_CCR_X;
pub const BIT_CCR_N: u16 = cpu::BIT_CCR_N;
pub const BIT_CCR_Z: u16 = cpu::BIT_CCR_Z;
pub const BIT_CCR_V: u16 = cpu::BIT_CCR_V;
pub const BIT_CCR_C: u16 = cpu::BIT_CCR_C;
pub const MASK_PHYSICAL_ADDRESS: u32 = physical_memory::MASK_PHYSICAL_ADDRESS;
pub const MASK_WORD_ADDRESS: u32 = physical_memory::MASK_WORD_ADDRESS;
pub const RESET_VECTOR_BASE: u32 = cpu::vector::addr(cpu::vector::RESET_SSP);
pub const CIA_A_PORT_A: u32 = config::cia_reg::cia_a::REGISTER_PRA;
pub const MEMORY_DIFF_BYTES: usize = debugger::studio::MEMORY_DIFF_BYTES;
pub const DEFAULT_TEMPORAL_CAPACITY: usize = debugger::DEFAULT_TEMPORAL_CAPACITY;

/// A copy of the stopped CPU with readers for registers and execution status.
/// The private backing preserves exact comparisons between stopped CPU states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuInspection(CpuState);

impl CpuInspection {
    pub(crate) fn capture(state: &CpuState) -> Self {
        Self(state.clone())
    }

    pub fn d_long(&self, index: usize) -> u32 {
        self.0.d_long(index)
    }

    pub fn d_byte(&self, index: usize) -> u8 {
        self.0.d_byte(index)
    }

    pub fn a_long(&self, index: usize) -> u32 {
        self.0.a_long(index)
    }

    pub fn pc(&self) -> u32 {
        self.0.pc()
    }

    pub fn instruction_pc(&self) -> u32 {
        self.0.instruction_pc()
    }

    pub fn ir(&self) -> u16 {
        self.0.ir()
    }

    pub fn irc(&self) -> u16 {
        self.0.micro().irc
    }

    pub fn sr(&self) -> u16 {
        self.0.sr()
    }

    pub fn usp(&self) -> u32 {
        self.0.usp()
    }

    pub fn ssp(&self) -> u32 {
        self.0.ssp()
    }

    pub fn interrupt_mask(&self) -> u8 {
        self.0.interrupt_mask()
    }

    pub fn is_supervisor(&self) -> bool {
        self.0.is_supervisor()
    }

    pub fn is_stopped(&self) -> bool {
        self.0.is_stopped()
    }

    pub fn is_halted(&self) -> bool {
        self.0.is_halted()
    }
}

/// Timing and staging values for the active micro-operation.
#[derive(Debug)]
pub struct MicrocodeInspection {
    pub step: u16,
    pub steps: usize,
    pub cck1: bool,
    pub clocks_remaining: u16,
    pub instruction_clocks_remaining: u32,
    pub instruction_ccks_remaining: u32,
    pub addr1: u32,
    pub addr2: u32,
    pub source: u32,
    pub destination: u32,
    pub ea_addr: u32,
}

impl MicrocodeInspection {
    fn capture(state: &CpuState) -> Self {
        let micro = state.micro();
        let clocks_per_cck = cpu::MicroStep::CCK_CLOCKS;
        let upcoming: u32 = micro
            .current_steps
            .iter()
            .skip(usize::from(micro.micro_step) + 1)
            .map(|step| u32::from(step.base_clocks))
            .sum();
        let instruction_clocks_remaining = u32::from(micro.clocks_remaining) + upcoming;
        Self {
            step: micro.micro_step,
            steps: micro.current_steps.len(),
            cck1: (state.cycle_counter() & u64::from(clocks_per_cck)) == 0,
            clocks_remaining: micro.clocks_remaining,
            instruction_clocks_remaining,
            instruction_ccks_remaining: (instruction_clocks_remaining + 1)
                / u32::from(clocks_per_cck),
            addr1: micro.addr1,
            addr2: micro.addr2,
            source: micro.source,
            destination: micro.destination,
            ea_addr: micro.ea_addr,
        }
    }
}

/// Read-only physical memory copied at the same stop as the CPU registers.
pub struct MemoryInspection(PhysicalMemory);

impl fmt::Debug for MemoryInspection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryInspection")
            .finish_non_exhaustive()
    }
}

impl MemoryInspection {
    pub fn read_byte_debug(&self, address: u32) -> u8 {
        self.0.read_byte_debug(address)
    }

    pub fn read_word_debug(&self, address: u32) -> u16 {
        self.0.read_word_debug(address)
    }

    pub fn chip_ram_blocked(&self) -> bool {
        self.0.chip_ram_blocked
    }
}

/// The result of decoding a single instruction from copied memory.
#[derive(Debug)]
pub struct Disassembly(debugger::Disassembly);

impl Disassembly {
    pub fn words(&self) -> &[u16] {
        &self.0.words[..self.0.word_count]
    }

    pub fn mnemonic(&self) -> &str {
        self.0.mnemonic
    }

    pub fn operands(&self) -> &str {
        &self.0.operands
    }

    pub fn format_line(&self) -> String {
        self.0.format_line()
    }
}

pub fn disassemble(memory: &MemoryInspection, pc: u32) -> (Disassembly, u32) {
    let (instruction, length) =
        debugger::disassemble(pc, |address| memory.read_word_debug(address));
    (Disassembly(instruction), length)
}

pub fn find_aligned_disassembly_start(
    memory: &MemoryInspection,
    target_pc: u32,
    prior_instructions: usize,
    known_boundaries: &[u32],
) -> u32 {
    debugger::find_aligned_disassembly_start(
        target_pc,
        prior_instructions,
        |address| memory.read_word_debug(address),
        known_boundaries,
    )
}

pub fn assemble_instruction(text: &str, pc: u32) -> Result<Vec<u16>, String> {
    debugger::assemble_instruction(text, pc)
}

#[derive(Debug)]
pub struct TraceEntry {
    pub cck: u64,
    pub pc: u32,
    pub opcode: u16,
    pub disassembly: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchAccess {
    Read,
    Write,
    Any,
}

impl WatchAccess {
    fn from_core(value: debugger::WatchAccess) -> Self {
        match value {
            debugger::WatchAccess::Read => Self::Read,
            debugger::WatchAccess::Write => Self::Write,
            debugger::WatchAccess::Any => Self::Any,
        }
    }

    fn into_core(self) -> debugger::WatchAccess {
        match self {
            Self::Read => debugger::WatchAccess::Read,
            Self::Write => debugger::WatchAccess::Write,
            Self::Any => debugger::WatchAccess::Any,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionRegister {
    D(u8),
    A(u8),
    PC,
    SR,
    CCR,
}

impl ConditionRegister {
    fn from_core(value: debugger::ConditionRegister) -> Self {
        match value {
            debugger::ConditionRegister::D(index) => Self::D(index),
            debugger::ConditionRegister::A(index) => Self::A(index),
            debugger::ConditionRegister::PC => Self::PC,
            debugger::ConditionRegister::SR => Self::SR,
            debugger::ConditionRegister::CCR => Self::CCR,
        }
    }

    fn into_core(self) -> debugger::ConditionRegister {
        match self {
            Self::D(index) => debugger::ConditionRegister::D(index),
            Self::A(index) => debugger::ConditionRegister::A(index),
            Self::PC => debugger::ConditionRegister::PC,
            Self::SR => debugger::ConditionRegister::SR,
            Self::CCR => debugger::ConditionRegister::CCR,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Lte,
    Gte,
    MaskEq,
}

impl ConditionOp {
    fn from_core(value: debugger::ConditionOp) -> Self {
        match value {
            debugger::ConditionOp::Eq => Self::Eq,
            debugger::ConditionOp::Ne => Self::Ne,
            debugger::ConditionOp::Lt => Self::Lt,
            debugger::ConditionOp::Gt => Self::Gt,
            debugger::ConditionOp::Lte => Self::Lte,
            debugger::ConditionOp::Gte => Self::Gte,
            debugger::ConditionOp::MaskEq => Self::MaskEq,
        }
    }

    fn into_core(self) -> debugger::ConditionOp {
        match self {
            Self::Eq => debugger::ConditionOp::Eq,
            Self::Ne => debugger::ConditionOp::Ne,
            Self::Lt => debugger::ConditionOp::Lt,
            Self::Gt => debugger::ConditionOp::Gt,
            Self::Lte => debugger::ConditionOp::Lte,
            Self::Gte => debugger::ConditionOp::Gte,
            Self::MaskEq => debugger::ConditionOp::MaskEq,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakpointCondition {
    pub register: ConditionRegister,
    pub op: ConditionOp,
    pub value: u32,
    pub mask: Option<u32>,
}

impl BreakpointCondition {
    pub fn eq(register: ConditionRegister, value: u32) -> Self {
        Self {
            register,
            op: ConditionOp::Eq,
            value,
            mask: None,
        }
    }

    pub fn format(&self) -> String {
        self.to_core().format()
    }

    fn from_core(condition: &debugger::BreakpointCondition) -> Self {
        Self {
            register: ConditionRegister::from_core(condition.register),
            op: ConditionOp::from_core(condition.op),
            value: condition.value,
            mask: condition.mask,
        }
    }

    fn to_core(&self) -> debugger::BreakpointCondition {
        debugger::BreakpointCondition {
            register: self.register.into_core(),
            op: self.op.into_core(),
            value: self.value,
            mask: self.mask,
        }
    }
}

#[derive(Debug)]
pub struct PcBreakpoint {
    pub addr: u32,
    pub enabled: bool,
    pub condition: Option<BreakpointCondition>,
}

#[derive(Debug)]
pub struct MemoryWatchpoint {
    pub start: u32,
    pub end: u32,
    pub access: WatchAccess,
    pub enabled: bool,
}

impl MemoryWatchpoint {
    fn from_core(watchpoint: &debugger::MemoryWatchpoint) -> Self {
        Self {
            start: watchpoint.start,
            end: watchpoint.end,
            access: WatchAccess::from_core(watchpoint.access),
            enabled: watchpoint.enabled,
        }
    }
}

/// Detached breakpoint and watchpoint edits for a future owner command.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BreakpointManager(debugger::BreakpointManager);

impl BreakpointManager {
    pub(crate) fn into_core(self) -> Result<debugger::BreakpointManager, String> {
        if self.0.pc_breakpoints.iter().any(|bp| {
            bp.condition.as_ref().is_some_and(|condition| {
                matches!(
                    condition.register,
                    debugger::ConditionRegister::D(index) | debugger::ConditionRegister::A(index)
                        if usize::from(index) >= REGISTER_COUNT
                )
            })
        }) {
            return Err("Invalid breakpoint condition register index".into());
        }
        Ok(self.0)
    }

    pub fn pc_breakpoints(&self) -> impl ExactSizeIterator<Item = PcBreakpoint> + '_ {
        self.0.pc_breakpoints.iter().map(|bp| PcBreakpoint {
            addr: bp.addr,
            enabled: bp.enabled,
            condition: bp.condition.as_ref().map(BreakpointCondition::from_core),
        })
    }

    pub fn watchpoints(&self) -> impl ExactSizeIterator<Item = MemoryWatchpoint> + '_ {
        self.0.watchpoints.iter().map(MemoryWatchpoint::from_core)
    }

    pub fn add_pc_breakpoint(&mut self, address: u32) {
        self.0.add_pc_breakpoint(address);
    }

    pub fn add_conditional_breakpoint(&mut self, address: u32, condition: BreakpointCondition) {
        self.0
            .add_conditional_breakpoint(address, condition.to_core());
    }

    pub fn check_pc(&self, address: u32) -> bool {
        self.0.check_pc(address)
    }

    pub fn has_pc_breakpoint(&self, address: u32) -> bool {
        self.0.has_pc_breakpoint(address)
    }

    pub fn set_pc_breakpoint_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(breakpoint) = self.0.pc_breakpoints.get_mut(index) {
            breakpoint.enabled = enabled;
        }
    }

    pub fn remove_pc_breakpoint(&mut self, address: u32) {
        self.0.remove_pc_breakpoint(address);
    }

    pub fn remove_pc_breakpoint_at(&mut self, index: usize) {
        if index < self.0.pc_breakpoints.len() {
            self.0.pc_breakpoints.remove(index);
        }
    }

    pub fn add_watchpoint(&mut self, start: u32, end: u32, access: WatchAccess) {
        self.0.add_watchpoint(start, end, access.into_core());
    }

    pub fn find_watchpoint_at(&self, address: u32) -> Option<MemoryWatchpoint> {
        self.0
            .find_watchpoint_at(address)
            .map(MemoryWatchpoint::from_core)
    }

    pub fn toggle_byte_watchpoint(&mut self, address: u32, access: WatchAccess) {
        self.0.toggle_byte_watchpoint(address, access.into_core());
    }

    pub fn remove_watchpoints_at(&mut self, address: u32) {
        self.0.remove_watchpoints_at(address);
    }

    pub fn set_watchpoint_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(watchpoint) = self.0.watchpoints.get_mut(index) {
            watchpoint.enabled = enabled;
        }
    }

    pub fn remove_watchpoint(&mut self, index: usize) {
        self.0.remove_watchpoint(index);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HistoryPoint {
    pub cck: u64,
    pub pc: u32,
}

/// Timeline navigation needs positions and PCs; CPU snapshots stay with the owner.
#[derive(Debug)]
pub struct HistoryInspection {
    points: Vec<HistoryPoint>,
    pub scrub_cursor: Option<usize>,
    capacity: usize,
    recording: bool,
}

impl HistoryInspection {
    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn get_chronological(&self, index: usize) -> Option<&HistoryPoint> {
        self.points.get(index)
    }

    pub fn find_matches_by_pc(&self, pc: u32, limit: usize) -> Vec<(usize, u64)> {
        self.points
            .iter()
            .enumerate()
            .filter(|(_, point)| point.pc == pc)
            .take(limit)
            .map(|(index, point)| (index, point.cck))
            .collect()
    }
}

#[derive(Debug)]
pub struct HostInspection {
    pub cpu: CpuInspection,
    memory: MemoryInspection,
    pub microcode: MicrocodeInspection,
    pub trace: Vec<TraceEntry>,
    pub breakpoints: BreakpointManager,
    pub temporal: HistoryInspection,
    pub cck: u64,
    pub instructions_executed: u64,
    pub previous_cpu: Option<CpuInspection>,
    pub previous_bytes: [u8; MEMORY_DIFF_BYTES],
    pub previous_base: u32,
}

impl HostInspection {
    pub fn memory(&self) -> &MemoryInspection {
        &self.memory
    }

    pub(crate) fn capture(machine: &A500Machine, studio: &Studio) -> Self {
        let history = &studio.temporal;
        Self {
            cpu: CpuInspection::capture(&machine.cpu.state),
            memory: MemoryInspection(machine.physical_memory.clone()),
            microcode: MicrocodeInspection::capture(&machine.cpu.state),
            trace: (0..studio.debugger.trace.len())
                .filter_map(|index| studio.debugger.trace.get(index))
                .map(|entry| TraceEntry {
                    cck: entry.cck,
                    pc: entry.pc,
                    opcode: entry.opcode,
                    disassembly: entry.disassembly.clone(),
                })
                .collect(),
            breakpoints: BreakpointManager(studio.debugger.breakpoints.clone()),
            temporal: HistoryInspection {
                points: (0..history.len())
                    .filter_map(|index| history.get_chronological(index))
                    .map(|frame| HistoryPoint {
                        cck: frame.cck,
                        pc: frame.pc,
                    })
                    .collect(),
                scrub_cursor: history.scrub_cursor,
                capacity: history.capacity(),
                recording: history.is_recording(),
            },
            cck: machine.cck,
            instructions_executed: machine.instructions,
            previous_cpu: studio.prev_cpu_state.as_ref().map(CpuInspection::capture),
            previous_bytes: studio.prev_hex_bytes,
            previous_base: studio.prev_hex_base,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/host_runtime_memory_inspection.rs"]
mod host_runtime_memory_inspection;
