//! Copy stopped machine and debugger values into the Exchange protocol.

use crate::inspection::{
    BreakpointManager, CpuInspection, HistoryInspection, HistoryPoint, HostInspection,
    MemoryInspection, MicrocodeInspection, TraceEntry,
};
use cpu::CpuState;
use debugger::studio::Studio;
use machine_loop::A500Machine;

impl CpuInspection {
    pub(in crate::worker) fn capture(state: &CpuState) -> Self {
        Self {
            data: std::array::from_fn(|index| state.d_long(index)),
            address: std::array::from_fn(|index| state.a_long(index)),
            pc: state.pc(),
            instruction_pc: state.instruction_pc(),
            ir: state.ir(),
            sr: state.sr(),
            usp: state.usp(),
            ssp: state.ssp(),
            interrupt_mask: state.interrupt_mask(),
            irc: state.micro().irc,
            supervisor: state.is_supervisor(),
            stopped: state.is_stopped(),
            halted: state.is_halted(),
            // Fixture comparisons include CPU latches and the active micro-operation sequence.
            #[cfg(any(test, feature = "native-test-observation"))]
            exact_state: format!("{state:?}"),
        }
    }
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

impl HostInspection {
    pub(super) fn capture(machine: &A500Machine, studio: &Studio) -> Self {
        let history = &studio.temporal;
        Self {
            cpu: CpuInspection::capture(&machine.cpu.state),
            memory: MemoryInspection(machine.memory_bus.memory_snapshot()),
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
