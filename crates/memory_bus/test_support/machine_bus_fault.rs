//! Fault injection for native host shutdown tests.

use crate::{BusResult, MachineBus};

impl MachineBus {
    /// Makes live CPU word reads from bank zero fail after fixture setup.
    pub fn fail_bank_zero_word_reads(&mut self) {
        self.banks[0].read_word = fail_read;
    }
}

fn fail_read(_: &mut MachineBus, _: u32) -> (BusResult<u16>, bool) {
    config::fatal_emulation_error(format_args!("Injected internal invariant for GUI shutdown"));
}
