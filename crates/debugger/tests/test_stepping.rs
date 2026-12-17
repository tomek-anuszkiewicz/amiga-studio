#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::Cpu;
#[path = "support/binary_loader.rs"]
mod binary_loader;

use binary_loader::inject_binary;
use debugger::Debugger;
use machine_loop::memory_bus::MemoryState;

#[test]
fn test_debugger_stepping_and_breakpoints() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    let mut cpu = Cpu::new();
    let mut dbg = Debugger::new();

    // 3 NOPs ($4E71)
    bus.write_word_debug(0x1000, 0x4E71);
    bus.write_word_debug(0x1002, 0x4E71);
    bus.write_word_debug(0x1004, 0x4E71);
    cpu.set_pc_and_prime_prefetch(0x1000, &mut bus.cpu_bus());

    // Breakpoint at $1004
    dbg.breakpoints.add_pc_breakpoint(0x1004);

    // Run until breakpoint
    let executed = dbg.run_until_breakpoint(&mut cpu, &mut bus, 10);
    assert_eq!(executed, 2); // Executed $1000 and $1002, stopped at $1004
    assert_eq!(cpu.state.pc().wrapping_sub(4), 0x1004);
}

#[test]
fn test_debugger_trace_buffer_and_breakpoints() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    let mut cpu = Cpu::new();
    let mut dbg = Debugger::new();

    // Load NOPs at $001000..$001006
    bus.write_word_debug(0x001000, 0x4E71);
    bus.write_word_debug(0x001002, 0x4E71);
    bus.write_word_debug(0x001004, 0x4E71);

    cpu.set_pc_and_prime_prefetch(0x001000, &mut bus.cpu_bus());

    // Set breakpoint at $001004
    dbg.breakpoints.add_pc_breakpoint(0x001004);
    assert!(dbg.breakpoints.check_pc(0x001004));

    // Step first instruction
    dbg.step_instruction(&mut cpu, &mut bus);
    assert_eq!(dbg.trace.len(), 1);

    let entries = dbg.trace.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].opcode, 0x4E71);
}

#[test]
fn test_debugger_stepping_and_trace_recording() {
    let mut bus = MemoryState::new();
    let mut cpu = Cpu::new();
    let mut dbg = Debugger::new();

    // Load NOP at $001000
    let code = [0x4E, 0x71, 0x4E, 0x71];
    inject_binary(&mut cpu, &mut bus, 0x001000, &code, true).unwrap();

    assert_eq!(dbg.trace.len(), 0);

    let clocks = dbg.step_instruction(&mut cpu, &mut bus);
    assert_eq!(clocks, 4); // NOP takes 4 CPU clocks
    assert_eq!(dbg.current_cck, 2); // 4 clocks = 2 CCK
    assert_eq!(dbg.trace.len(), 1);

    let entry = dbg.trace.get(0).unwrap();
    assert_eq!(entry.pc, 0x001000);
    assert_eq!(entry.opcode, 0x4E71);
    assert!(entry.disassembly.contains("NOP"));
}
