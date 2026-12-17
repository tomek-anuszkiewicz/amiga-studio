//! Load a synthetic guest program into a debugger session.

pub mod binary_loader;

use binary_loader::inject_binary;
use config::address_map::KICKSTART_BASE;
use debugger::DebuggerSession;
use physical_memory::{KickstartSizeError, MASK_PHYSICAL_ADDRESS};
use save_state::SourceImage;

pub trait LoadBinaryFixture {
    fn load_binary(
        &mut self,
        target_addr: u32,
        data: &[u8],
        auto_prime: bool,
    ) -> Result<usize, KickstartSizeError>;
}

impl LoadBinaryFixture for DebuggerSession {
    fn load_binary(
        &mut self,
        target_addr: u32,
        data: &[u8],
        auto_prime: bool,
    ) -> Result<usize, KickstartSizeError> {
        let written = inject_binary(
            &mut self.machine.cpu,
            &mut self.machine.physical_memory,
            target_addr,
            data,
            auto_prime,
        )?;
        self.machine.set_boot_overlay(false);
        if auto_prime {
            self.control().invalidate_instruction_tracking();
        }
        if target_addr & MASK_PHYSICAL_ADDRESS == KICKSTART_BASE
            && self.machine.physical_memory.kickstart_rom() == data
        {
            self.sources.rom = Some(SourceImage {
                name: None,
                bytes: data.to_vec(),
            });
        }
        Ok(written)
    }
}
