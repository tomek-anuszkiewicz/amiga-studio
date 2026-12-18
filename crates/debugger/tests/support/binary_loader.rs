//! Inject a synthetic guest program into physical memory.

use cpu::Cpu;
use machine_loop::memory_bus::{CpuBus, KickstartSizeError, MachineBus, MemoryState};

pub trait BinaryMemory {
    fn is_low_memory_overlay_active(&self) -> bool;
    fn set_overlay(&mut self, enabled: bool);
    fn write_program(&mut self, address: u32, data: &[u8]) -> Result<usize, KickstartSizeError>;
    fn storage_cpu_bus(&mut self) -> CpuBus<'_>;
}

impl BinaryMemory for MemoryState {
    fn is_low_memory_overlay_active(&self) -> bool {
        self.is_low_memory_overlay_active()
    }

    fn set_overlay(&mut self, enabled: bool) {
        if enabled {
            self.map_kickstart_to_low_memory();
        } else {
            self.map_chip_ram_to_low_memory();
        }
    }

    fn write_program(&mut self, address: u32, data: &[u8]) -> Result<usize, KickstartSizeError> {
        self.write_bytes_debug(address, data)
    }

    fn storage_cpu_bus(&mut self) -> CpuBus<'_> {
        self.cpu_bus()
    }
}

impl BinaryMemory for MachineBus {
    fn is_low_memory_overlay_active(&self) -> bool {
        self.is_low_memory_overlay_active()
    }

    fn set_overlay(&mut self, enabled: bool) {
        self.set_boot_overlay(enabled);
    }

    fn write_program(&mut self, address: u32, data: &[u8]) -> Result<usize, KickstartSizeError> {
        self.write_storage_bytes_debug(address, data)
    }

    fn storage_cpu_bus(&mut self) -> CpuBus<'_> {
        self.storage_cpu_bus()
    }
}

/// Optionally set the program counter and prime prefetch after a successful write.
pub fn inject_binary(
    cpu: &mut Cpu,
    bus: &mut impl BinaryMemory,
    target_addr: u32,
    data: &[u8],
    auto_prime: bool,
) -> Result<usize, KickstartSizeError> {
    // Disengage Kickstart low-memory boot overlay so physical Chip RAM is accessible
    let overlay_was_active = bus.is_low_memory_overlay_active();
    bus.set_overlay(false);

    let written = match bus.write_program(target_addr, data) {
        Ok(written) => written,
        Err(error) => {
            if overlay_was_active {
                bus.set_overlay(true);
            }
            return Err(error);
        }
    };

    if auto_prime {
        // If stack pointer is zero, set default SP to top of 512KB Chip RAM ($080000)
        if cpu.state.a_long(cpu::state::REGISTER_STACK_POINTER) == 0 {
            cpu.state.set_a_long(
                cpu::state::REGISTER_STACK_POINTER,
                machine_loop::memory_bus::DEFAULT_BOOT_SSP,
            );
            cpu.state
                .set_ssp(machine_loop::memory_bus::DEFAULT_BOOT_SSP);
        }
        cpu.set_pc_and_prime_prefetch(target_addr, &mut bus.storage_cpu_bus());
    }

    Ok(written)
}
