#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/binary_fixture.rs"]
mod binary_fixture;

use binary_fixture::{binary_loader::inject_binary, LoadBinaryFixture};
use cpu::Cpu;
use physical_memory::PhysicalMemory;

const DEFAULT_TARGET_ADDRESS: u32 = 0x001000;

#[test]
fn rejected_rom_load_preserves_cpu_memory_and_overlay() {
    let mut session = debugger::DebuggerSession::new();
    for overlay in [true, false] {
        if !overlay {
            session.machine.physical_memory.map_chip_ram_to_low_memory();
        }
        let before = session.save_state();
        let error = session
            .load_binary(0xFC0000, &vec![0x55; 524288], true)
            .unwrap_err();
        assert_eq!(error.actual, 524288);
        assert_eq!(
            error.to_string(),
            "Kickstart ROM must be exactly 256 KiB (262144 bytes); received 524288 bytes."
        );
        assert_eq!(session.save_state(), before);
    }
}

#[test]
fn test_inject_binary_with_auto_prime() {
    let mut bus = PhysicalMemory::new();
    let mut cpu = Cpu::new();

    // SP is 0 initially in raw Cpu::new()
    assert_eq!(cpu.state.a_long(7), 0);

    // Code: NOP ($4E71), RTS ($4E75)
    let code: [u8; 4] = [0x4E, 0x71, 0x4E, 0x75];
    let written = inject_binary(&mut cpu, &mut bus, DEFAULT_TARGET_ADDRESS, &code, true).unwrap();
    assert_eq!(written, 4);

    // Verify written memory
    assert_eq!(bus.read_word_debug(0x001000), 0x4E71);
    assert_eq!(bus.read_word_debug(0x001002), 0x4E75);

    // Verify PC primed: after prefetch of 2 words, PC is at $001004, IR is $4E71, IRC is $4E75
    assert_eq!(cpu.state.pc(), 0x001004);
    assert_eq!(cpu.state.ir(), 0x4E71);
    assert_eq!(cpu.state.prefetch(), 0x4E75);

    // Verify SP auto-initialized to 512KB Chip RAM top ($080000)
    assert_eq!(cpu.state.a_long(7), 0x080000);
    assert_eq!(cpu.state.ssp(), 0x080000);

    // If SP is already non-zero, auto-prime should preserve existing a_long(7)
    cpu.state.set_a_long(7, 0x070000);
    let _ = inject_binary(&mut cpu, &mut bus, DEFAULT_TARGET_ADDRESS, &code, true).unwrap();
    assert_eq!(cpu.state.a_long(7), 0x070000);
}

#[test]
fn test_inject_binary_without_auto_prime_preserves_cpu() {
    let mut bus = PhysicalMemory::new();
    let mut cpu = Cpu::new();

    cpu.state.set_pc(0x005000);
    cpu.state.set_a_long(7, 0x004000);

    let code: [u8; 2] = [0x4E, 0x71];
    let written = inject_binary(&mut cpu, &mut bus, 0x002000, &code, false).unwrap();
    assert_eq!(written, 2);

    // Memory was updated
    assert_eq!(bus.read_word_debug(0x002000), 0x4E71);

    // CPU state was untouched
    assert_eq!(cpu.state.pc(), 0x005000);
    assert_eq!(cpu.state.a_long(7), 0x004000);
}

#[test]
fn test_binary_loader_and_prefetch_priming() {
    let mut bus = PhysicalMemory::new();
    let mut cpu = Cpu::new();

    // NOP (0x4E71), NOP (0x4E71), RTS (0x4E75)
    let code: [u8; 6] = [0x4E, 0x71, 0x4E, 0x71, 0x4E, 0x75];
    let written = inject_binary(&mut cpu, &mut bus, 0x002000, &code, true).unwrap();

    assert_eq!(written, 6);
    assert_eq!(bus.read_word_debug(0x002000), 0x4E71);
    assert_eq!(bus.read_word_debug(0x002002), 0x4E71);
    assert_eq!(bus.read_word_debug(0x002004), 0x4E75);

    // Prefetch verification
    assert_eq!(cpu.state.ir(), 0x4E71);
    assert_eq!(cpu.state.prefetch(), 0x4E71);
    assert_eq!(cpu.state.pc(), 0x002004); // Next prefetch target
}

#[test]
fn test_load_binary_at_custom_screen_address() {
    let mut bus = PhysicalMemory::new();
    let mut cpu = Cpu::new();

    // Verify injecting into high custom screen address $070000
    let custom_addr = 0x070000;
    let code = [0x4E, 0x71, 0x32, 0x00]; // NOP, MOVE.W D0, D1
    let written = inject_binary(&mut cpu, &mut bus, custom_addr, &code, true).unwrap();

    assert_eq!(written, 4);
    assert_eq!(bus.read_word_debug(custom_addr), 0x4E71);
    assert_eq!(bus.read_word_debug(custom_addr + 2), 0x3200);
    assert_eq!(cpu.state.ir(), 0x4E71);
}
