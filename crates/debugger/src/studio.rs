//! Developer Studio controls operating on a borrowed live machine.

use crate::stepping::Debugger;
use crate::temporal::{TemporalHistory, DEFAULT_TEMPORAL_CAPACITY, PAL_FRAME_CCK};
use cpu::CpuState;
use machine_loop::{execution::MAX_FRAME_SLICE_CCK, A500Machine};

pub const MEMORY_DIFF_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepBoundary {
    Field,
    Line,
}

#[derive(Debug, Clone)]
pub struct Studio {
    pub debugger: Debugger,
    pub temporal: TemporalHistory,
    pub prev_cpu_state: Option<CpuState>,
    pub prev_hex_bytes: [u8; MEMORY_DIFF_BYTES],
    pub prev_hex_base: u32,
    pub instructions_executed: u64,
    live_cpu_state: Option<CpuState>,
    instruction_recorded: bool,
    step: Option<StepBoundary>,
}

impl Default for Studio {
    fn default() -> Self {
        let mut temporal = TemporalHistory::new(DEFAULT_TEMPORAL_CAPACITY);
        temporal.set_recording(false);
        Self {
            debugger: Debugger::new(),
            temporal,
            prev_cpu_state: None,
            prev_hex_bytes: [0; MEMORY_DIFF_BYTES],
            prev_hex_base: 0,
            instructions_executed: 0,
            live_cpu_state: None,
            instruction_recorded: false,
            step: None,
        }
    }
}

impl Studio {
    pub fn control<'a>(&'a mut self, machine: &'a mut A500Machine) -> StudioControl<'a> {
        StudioControl {
            studio: self,
            machine,
        }
    }

    pub fn stepping(&self) -> bool {
        self.step.is_some()
    }

    /// Discard tracking for a CPU that was replaced by a reset, restore or PC edit.
    pub fn invalidate_instruction_tracking(&mut self) {
        self.instruction_recorded = false;
    }
}

#[derive(Debug)]
pub struct StudioControl<'a> {
    studio: &'a mut Studio,
    machine: &'a mut A500Machine,
}

impl StudioControl<'_> {
    pub fn synchronize_inspection(&mut self) {
        self.studio.debugger.current_cck = self.machine.cck;
        self.studio.instructions_executed = self.machine.instructions;
        self.capture_memory_snapshot(self.studio.prev_hex_base);
        self.studio.prev_cpu_state = Some(self.machine.cpu.state.clone());
    }

    pub fn detach(&mut self) {
        self.jump_to_live_head();
        if self.studio.stepping() {
            self.machine.stop();
            self.studio.step = None;
        }
        self.studio.prev_cpu_state = None;
        self.studio.invalidate_instruction_tracking();
    }

    pub fn reset_tracking(&mut self, cold: bool) {
        self.studio.step = None;
        self.studio.live_cpu_state = None;
        self.studio.temporal.scrub_cursor = None;
        self.studio.prev_cpu_state = None;
        self.studio.invalidate_instruction_tracking();
        if cold {
            self.studio.temporal.clear();
            self.studio.debugger.trace.clear();
            self.studio.debugger.current_cck = 0;
            self.studio.instructions_executed = 0;
        }
    }

    fn finish_run(&mut self) {
        let continuous = !self.studio.stepping();
        self.machine.stop();
        self.studio.step = None;
        if continuous {
            self.synchronize_inspection();
        }
    }

    /// Captures a 256-byte snapshot of memory around `base_addr` for diff highlighting
    pub fn capture_memory_snapshot(&mut self, base_addr: u32) {
        for i in 0..MEMORY_DIFF_BYTES {
            let addr = base_addr.wrapping_add(i as u32) & physical_memory::MASK_PHYSICAL_ADDRESS;
            self.studio.prev_hex_bytes[i] = self.machine.physical_memory.read_byte_debug(addr);
        }
        self.studio.prev_hex_base = base_addr;
    }

    /// Step the live CPU through its next instruction completion.
    pub fn step_instruction(&mut self) {
        self.jump_to_live_head();
        self.prepare_step();
        'instruction: loop {
            self.machine
                .floppy
                .reserve_recording_interval(MAX_FRAME_SLICE_CCK);
            for _ in 0..MAX_FRAME_SLICE_CCK {
                let previous = self.machine.cck;
                let completed = self.machine.step_cck();
                if self.machine.cck.wrapping_sub(previous) != 1 {
                    self.invalidate_instruction_tracking();
                    break 'instruction;
                }
                self.observe_cck(completed);
                if completed
                    || self.machine.cpu.state.is_halted()
                    || self.machine.cpu.state.is_stopped()
                {
                    break 'instruction;
                }
            }
        }
    }

    pub fn invalidate_instruction_tracking(&mut self) {
        self.machine.instruction_started = false;
        self.studio.invalidate_instruction_tracking();
    }

    fn prepare_step(&mut self) {
        self.capture_memory_snapshot(self.studio.prev_hex_base);
        self.studio.prev_cpu_state = Some(self.machine.cpu.state.clone());
        self.record_instruction();
    }

    fn record_instruction(&mut self) {
        if self.studio.instruction_recorded {
            return;
        }
        self.studio.instruction_recorded = true;
        let pc = self.machine.cpu.state.instruction_pc();
        if self.studio.temporal.is_recording() {
            self.studio.temporal.record(
                self.machine.cck,
                pc,
                self.machine.cpu.state.ir(),
                self.machine.cpu.state.clone(),
            );
        }
        let (disasm, _) = self
            .studio
            .debugger
            .disassemble_at(pc, &mut self.machine.physical_memory);
        self.studio.debugger.trace.record(
            self.machine.cck,
            pc,
            self.machine.cpu.state.ir(),
            disasm.format_line(),
            self.machine.cpu.state.clone(),
        );
    }

    /// Advance exactly one Color Clock.
    pub fn step_cck(&mut self) {
        self.jump_to_live_head();
        self.prepare_step();
        self.machine.floppy.reserve_recording_interval(1);
        let previous = self.machine.cck;
        let completed = self.machine.step_cck();
        if self.machine.cck.wrapping_sub(previous) != 1 {
            self.invalidate_instruction_tracking();
            self.studio.debugger.current_cck = self.machine.cck;
        } else {
            self.observe_cck(completed);
        }
    }

    fn observe_cck(&mut self, completed: bool) {
        self.machine.instruction_started = !completed;
        self.studio.debugger.current_cck = self.machine.cck;
        if completed {
            self.studio.instruction_recorded = false;
            self.machine.instructions = self.machine.instructions.saturating_add(1);
            self.studio.instructions_executed = self.machine.instructions;
        }
    }

    /// Run bounded Studio clocks, yielding at each completed video field.
    pub fn run_slice(&mut self, budget: usize) -> usize {
        self.run_slice_with(budget, |machine, clocks| {
            machine.floppy.reserve_recording_interval(clocks)
        })
    }

    /// The playback owner collects completed recordings within the startup reservation.
    pub fn run_playback_slice(&mut self, budget: usize) -> usize {
        self.run_slice_with(budget, |_, _| {})
    }

    fn run_slice_with(
        &mut self,
        budget: usize,
        mut prepare: impl FnMut(&mut A500Machine, usize),
    ) -> usize {
        if !self.machine.running {
            return 0;
        }
        let diagnostics = self.studio.stepping();
        let check_breakpoints = self
            .studio
            .debugger
            .breakpoints
            .pc_breakpoints
            .iter()
            .any(|bp| bp.enabled);
        let pause_at_field = self.machine.pause_at_field;
        let field = self.machine.denise.frame_builder.frame_number;
        let mut retired = 0;
        let budget = if budget != 0 && self.machine.cpu.state.is_halted() {
            self.machine.stop();
            0
        } else {
            budget
        };
        'slice: for start in (0..budget).step_by(MAX_FRAME_SLICE_CCK) {
            let clocks = (budget - start).min(MAX_FRAME_SLICE_CCK);
            prepare(self.machine, clocks);
            for _ in 0..clocks {
                // STOP waits for an interrupt while the rest of the machine advances.
                let needs_debugger = (check_breakpoints && !self.machine.instruction_started)
                    || (diagnostics && !self.studio.instruction_recorded);
                if needs_debugger && !self.machine.cpu.state.is_stopped() {
                    if check_breakpoints
                        && !self.machine.instruction_started
                        && self.studio.debugger.breakpoints.check_pc_with_state(
                            self.machine.cpu.state.instruction_pc(),
                            &self.machine.cpu.state,
                        )
                    {
                        self.machine.stop();
                        break 'slice;
                    }
                    if diagnostics && !self.studio.instruction_recorded {
                        self.prepare_step();
                    }
                }
                let line_finished = self.studio.step == Some(StepBoundary::Line)
                    && self.machine.agnus.next_cck_rolls_line();
                let previous = self.machine.cck;
                let completed = self.machine.step_cck();
                self.machine.instruction_started = !completed;
                if completed {
                    self.studio.instruction_recorded = false;
                    retired += 1;
                } else {
                    if self.machine.cck.wrapping_sub(previous) != 1 {
                        self.invalidate_instruction_tracking();
                        if diagnostics {
                            self.machine.stop();
                        }
                        break 'slice;
                    }
                    if self.machine.cpu.state.is_halted() {
                        self.machine.stop();
                        break 'slice;
                    }
                }
                if line_finished {
                    self.machine.stop();
                    break 'slice;
                }
                if self.machine.denise.frame_builder.frame_number != field {
                    if pause_at_field {
                        self.machine.stop();
                    }
                    break 'slice;
                }
            }
        }
        self.machine.instructions = self.machine.instructions.saturating_add(retired as u64);
        self.studio.instructions_executed = self.machine.instructions;
        self.studio.debugger.current_cck = self.machine.cck;
        if !self.machine.running {
            self.finish_run();
        }
        retired
    }

    /// Rewinds 1 step backward in execution history
    pub fn step_backward(&mut self) {
        self.step_backward_n(1);
    }

    /// Advances 1 step forward along recorded history towards live head
    pub fn step_forward(&mut self) {
        self.step_forward_n(1);
    }

    /// Rewinds by N steps in execution history
    fn step_backward_n(&mut self, delta: usize) {
        if let Some(target_idx) = self.studio.temporal.step_back_n(delta) {
            self.scrub_to_frame(target_idx);
        }
    }

    /// Advances by N steps in execution history toward live head
    pub fn step_forward_n(&mut self, delta: usize) {
        if let Some(target_idx) = self.studio.temporal.step_forward_n(delta) {
            self.scrub_to_frame(target_idx);
        } else {
            self.jump_to_live_head();
        }
    }

    /// Rewinds by ~1 PAL video frame (~70,824 CCKs)
    pub fn step_backward_frame(&mut self) {
        if let Some(target_idx) = self.studio.temporal.step_frame_back(PAL_FRAME_CCK) {
            self.scrub_to_frame(target_idx);
        }
    }

    /// Advances forward by ~1 PAL video frame (~70,824 CCKs)
    pub fn step_forward_frame(&mut self) {
        if let Some(target_idx) = self.studio.temporal.step_frame_forward(PAL_FRAME_CCK) {
            self.scrub_to_frame(target_idx);
        } else {
            self.jump_to_live_head();
        }
    }

    /// Scrubs directly to the frame closest to `target_cck`
    pub fn jump_to_cck(&mut self, target_cck: u64) {
        if let Some(target_idx) = self.studio.temporal.find_closest_cck(target_cck) {
            self.scrub_to_frame(target_idx);
        }
    }

    /// Scrubs to a historical snapshot in the ring buffer
    pub fn scrub_to_frame(&mut self, index: usize) {
        if let Some(frame) = self.studio.temporal.get_chronological(index) {
            if self.studio.temporal.scrub_cursor.is_none() && self.studio.live_cpu_state.is_none() {
                self.studio.live_cpu_state = Some(self.machine.cpu.state.clone());
            }
            self.machine.cpu.restore_state(frame.state.clone());
            self.studio.temporal.scrub_cursor = Some(index);
        }
    }

    /// Exits history scrub mode and returns to live head
    pub fn jump_to_live_head(&mut self) {
        if let Some(live) = self.studio.live_cpu_state.take() {
            self.machine.cpu.restore_state(live);
        }
        self.studio.temporal.scrub_cursor = None;
    }

    pub fn run(&mut self) {
        self.jump_to_live_head();
        self.studio.step = None;
        self.machine.run();
    }

    /// Request a field pause or interrupt an outstanding line step.
    pub fn request_pause(&mut self) {
        if self.studio.step == Some(StepBoundary::Line) {
            self.finish_run();
            return;
        }
        self.machine.request_pause();
        if !self.machine.running {
            self.finish_run();
        }
    }

    pub fn step_frame(&mut self) {
        self.start_step(StepBoundary::Field);
    }

    pub fn step_line(&mut self) {
        self.start_step(StepBoundary::Line);
    }

    fn start_step(&mut self, boundary: StepBoundary) {
        self.jump_to_live_head();
        self.machine.run();
        self.machine.pause_at_field = boundary == StepBoundary::Field;
        self.studio.step = Some(boundary);
    }
}
