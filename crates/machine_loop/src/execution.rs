//! Clock-boundary state shared by application playback and headless execution.

use crate::{floppy::FloppyRecording, A500Machine};

/// Maximum work between host control opportunities, slightly longer than a PAL field.
pub const MAX_FRAME_SLICE_CCK: usize = 72_000;

#[derive(Debug, Clone, Default)]
pub struct Execution {
    pub running: bool,
    pub pause_at_field: bool,
    pub instruction_started: bool,
    pub instructions: u64,
    completed_floppy_recordings: Vec<FloppyRecording>,
}

impl Execution {
    pub fn run(&mut self) {
        self.running = true;
        self.pause_at_field = false;
    }

    pub fn stop(&mut self) {
        self.running = false;
        self.pause_at_field = false;
    }

    pub fn reset_tracking(&mut self, cold: bool) {
        self.stop();
        self.instruction_started = false;
        if cold {
            self.instructions = 0;
        }
    }

    pub fn clear_floppy_recordings(&mut self) {
        self.completed_floppy_recordings.clear();
    }

    pub fn request_pause(&mut self, machine: &A500Machine) {
        if machine.denise.frame_cursor.field_finished {
            self.stop();
        }
        self.pause_at_field = self.running;
    }

    /// Run ordinary machine clocks up to the budget or the next completed field.
    pub fn run_slice(&mut self, machine: &mut A500Machine, budget: usize) -> usize {
        if !self.running {
            return 0;
        }
        self.collect_floppy_recordings(machine);
        if machine.cpu.state.is_halted() {
            self.stop();
            return 0;
        }
        let field = machine.denise.frame_builder.frame_number;
        let mut retired = 0;
        for _ in 0..budget {
            let previous = machine.cck;
            let completed = machine.step_cck();
            if machine.cck.wrapping_sub(previous) != 1 {
                self.instruction_started = false;
                break;
            }
            self.instruction_started = !completed;
            retired += usize::from(completed);
            let field_finished = machine.denise.frame_builder.frame_number != field;
            if machine.cpu.state.is_halted() || (field_finished && self.pause_at_field) {
                self.stop();
            }
            if !self.running || field_finished {
                break;
            }
            if machine.floppy.has_floppy_recordings() {
                self.collect_floppy_recordings(machine);
            }
        }
        self.collect_floppy_recordings(machine);
        self.instructions = self.instructions.saturating_add(retired as u64);
        retired
    }

    pub fn collect_floppy_recordings(&mut self, machine: &mut A500Machine) {
        if machine.floppy.has_floppy_recordings() {
            self.completed_floppy_recordings
                .extend(machine.floppy.take_floppy_recordings());
        }
    }

    /// Return decoded writes in completion order, including host-driven closures.
    pub fn take_floppy_recordings(&mut self, machine: &mut A500Machine) -> Vec<FloppyRecording> {
        self.collect_floppy_recordings(machine);
        core::mem::take(&mut self.completed_floppy_recordings)
    }
}
