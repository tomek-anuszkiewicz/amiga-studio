//! Clock-boundary state shared by application playback and headless execution.

use crate::A500Machine;

/// Maximum work between host control opportunities, slightly longer than a PAL field.
pub const MAX_FRAME_SLICE_CCK: usize = 72_000;

#[derive(Debug, Clone, Default)]
pub struct Execution {
    pub running: bool,
    pub pause_at_field: bool,
    pub instruction_started: bool,
    pub instructions: u64,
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
        if machine.cpu.state.is_halted() {
            self.stop();
            return 0;
        }
        let pause_at_field = self.pause_at_field;
        let field = machine.denise.frame_builder.frame_number;
        let mut retired = 0;
        'slice: for start in (0..budget).step_by(MAX_FRAME_SLICE_CCK) {
            let clocks = (budget - start).min(MAX_FRAME_SLICE_CCK);
            machine.floppy.reserve_recording_interval(clocks);
            for _ in 0..clocks {
                let previous = machine.cck;
                let completed = machine.step_cck();
                self.instruction_started = !completed;
                if completed {
                    retired += 1;
                } else {
                    if machine.cck.wrapping_sub(previous) != 1 {
                        self.instruction_started = false;
                        break 'slice;
                    }
                    if machine.cpu.state.is_halted() {
                        self.stop();
                        break 'slice;
                    }
                }
                if machine.denise.frame_builder.frame_number != field {
                    if pause_at_field {
                        self.stop();
                    }
                    break 'slice;
                }
            }
        }
        self.instructions = self.instructions.saturating_add(retired as u64);
        retired
    }
}
