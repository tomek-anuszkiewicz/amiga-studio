//! Clock-boundary state shared by application playback and headless execution.

use crate::A500Machine;

/// Maximum work between host control opportunities, slightly longer than a PAL field.
pub const MAX_FRAME_SLICE_CCK: usize = 72_000;

impl A500Machine {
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

    pub fn request_pause(&mut self) {
        if self.memory_bus.denise.frame_cursor.field_finished {
            self.stop();
        }
        self.pause_at_field = self.running;
    }

    /// Advance one CCK at a time until the receiver starts a field, execution stops,
    /// or the clock limit is reached. Return elapsed CCKs or `None` on reset.
    pub fn advance_to_receiver_field_start(
        &mut self,
        max_ccks: u32,
        mut advance: impl FnMut(&mut Self, usize) -> usize,
    ) -> Option<u64> {
        let start_cck = self.cck;
        let reset_generation = self.disk_activity_generation;
        while self.running
            && !self.memory_bus.denise.sync.field_started()
            && self.cck.wrapping_sub(start_cck) < u64::from(max_ccks)
        {
            advance(self, 1);
            if self.disk_activity_generation != reset_generation {
                return None;
            }
        }
        Some(self.cck.wrapping_sub(start_cck))
    }

    /// Run ordinary machine clocks up to the budget or the next completed field.
    pub fn run_slice(&mut self, budget: usize) -> usize {
        if !self.running {
            return 0;
        }
        if self.cpu.state.is_halted() {
            self.stop();
            return 0;
        }
        let pause_at_field = self.pause_at_field;
        let field = self.memory_bus.denise.frame_builder.frame_number;
        let mut retired = 0;
        for _ in 0..budget {
            let previous = self.cck;
            let completed = self.step_cck();
            self.instruction_started = !completed;
            if completed {
                retired += 1;
            } else {
                if self.cck.wrapping_sub(previous) != 1 {
                    self.instruction_started = false;
                    break;
                }
                if self.cpu.state.is_halted() {
                    self.stop();
                    break;
                }
            }
            if self.memory_bus.denise.frame_builder.frame_number != field {
                if pause_at_field {
                    self.stop();
                }
                break;
            }
        }
        self.instructions = self.instructions.saturating_add(retired as u64);
        retired
    }
}
