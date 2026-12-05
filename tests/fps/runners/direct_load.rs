//! Direct-load benchmark programs through the host's Chip RAM interface.

use machine_loop::A500Machine;

const ENTRY: u32 = 0x1000;
const INITIAL_SR: u16 = 0x2700;
const INITIAL_SSP: u32 = 0x7f000;

pub fn load(machine: &mut A500Machine, program: &[u8]) {
    machine.physical_memory.map_chip_ram_to_low_memory();
    machine.cpu.state.set_sr(INITIAL_SR);
    machine.cpu.state.set_ssp(INITIAL_SSP);
    for (offset, byte) in program.iter().copied().enumerate() {
        machine
            .physical_memory
            .write_byte_debug(ENTRY + offset as u32, byte);
    }
    machine.set_pc_and_prime_prefetch(ENTRY);
}
