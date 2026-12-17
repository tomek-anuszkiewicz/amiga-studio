//! Inject a synthetic guest program into physical memory.

use cpu::Cpu;
use machine_loop::memory_bus::MemoryState;

/// Optionally set the program counter and prime prefetch after a successful write.
pub fn inject_binary(
    cpu: &mut Cpu,
    bus: &mut MemoryState,
    target_addr: u32,
    data: &[u8],
    auto_prime: bool,
) -> Result<usize, machine_loop::memory_bus::KickstartSizeError> {
    // Disengage Kickstart low-memory boot overlay so physical Chip RAM is accessible
    let overlay_was_active = bus.is_low_memory_overlay_active();
    bus.map_chip_ram_to_low_memory();

    let written = match bus.write_bytes_debug(target_addr, data) {
        Ok(written) => written,
        Err(error) => {
            if overlay_was_active {
                bus.map_kickstart_to_low_memory();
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
        cpu.set_pc_and_prime_prefetch(target_addr, &mut bus.cpu_bus());
    }

    Ok(written)
}
