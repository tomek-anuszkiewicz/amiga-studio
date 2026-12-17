#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::Cpu;
use memory_bus::MemoryState;

#[test]
fn test_cpu_reset_status_and_vectors() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    // Setup initial SSP = $0007_0000 and PC = $0000_1000
    bus.write_word_debug(cpu::vector::addr(cpu::vector::RESET_SSP), 0x0007);
    bus.write_word_debug(cpu::vector::addr(cpu::vector::RESET_SSP) + 2, 0x0000);
    bus.write_word_debug(cpu::vector::addr(cpu::vector::RESET_PC), 0x0000);
    bus.write_word_debug(cpu::vector::addr(cpu::vector::RESET_PC) + 2, 0x1000);

    let mut cpu = Cpu::new();
    cpu.reset(&mut bus.cpu_bus());

    assert_eq!(cpu.state.sr(), cpu::SR_RESET_DEFAULT);
    assert_eq!(cpu.state.sr(), 0x2700);
    assert!(cpu.state.is_supervisor());
    assert_eq!(cpu.state.interrupt_mask(), 7);
    assert_eq!(cpu.state.ssp(), 0x0007_0000);
    assert_eq!(cpu.state.instruction_pc(), 0x0000_1000);
    assert_eq!(cpu.state.pc(), 0x0000_1004); // Prefetch pipeline primed 2 words forward

    // Vector addresses calculation
    assert_eq!(cpu::vector::addr(cpu::vector::RESET_SSP), 0x00);
    assert_eq!(cpu::vector::addr(cpu::vector::RESET_PC), 0x04);
    assert_eq!(cpu::vector::addr(cpu::vector::BUS_ERROR), 0x08);
    assert_eq!(cpu::vector::addr(cpu::vector::ADDRESS_ERROR), 0x0C);
    assert_eq!(cpu::vector::addr(cpu::vector::ZERO_DIVIDE), 0x14);
    assert_eq!(cpu::vector::addr(cpu::vector::CHK), 0x18);
    assert_eq!(cpu::vector::addr(cpu::vector::TRAPV), 0x1C);
    assert_eq!(cpu::vector::addr(cpu::vector::PRIVILEGE_VIOLATION), 0x20);
    assert_eq!(cpu::vector::addr(cpu::vector::AUTOVECTOR_BASE + 1), 0x64);
    assert_eq!(cpu::vector::addr(cpu::vector::TRAP_BASE), 0x80);
}

#[test]
fn test_cpu_reset_and_reset_warm() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    bus.write_word_debug(0, 0x0007);
    bus.write_word_debug(2, 0x0000);
    bus.write_word_debug(4, 0x0000);
    bus.write_word_debug(6, 0x2000);

    let mut cpu = Cpu::new();
    cpu.state.set_d_long(0, 0x12345678);
    cpu.state.set_a_long(0, 0x9ABCDEF0);
    cpu.state.set_usp(0x00054321);

    // Warm reset preserves D/A registers and USP
    cpu.reset_warm(&mut bus.cpu_bus());
    assert_eq!(cpu.state.d_long(0), 0x12345678);
    assert_eq!(cpu.state.a_long(0), 0x9ABCDEF0);
    assert_eq!(cpu.state.usp(), 0x00054321);
    assert_eq!(cpu.state.ssp(), 0x00070000);
    assert_eq!(cpu.state.instruction_pc(), 0x00002000);

    // Standard reset zeroes data/address registers and USP
    cpu.reset(&mut bus.cpu_bus());
    assert_eq!(cpu.state.d_long(0), 0);
    assert_eq!(cpu.state.a_long(0), 0);
    assert_eq!(cpu.state.usp(), 0);
    assert_eq!(cpu.state.ssp(), 0x00070000);
    assert_eq!(cpu.state.instruction_pc(), 0x00002000);
}

#[test]
fn test_cpu_reset_unaligned_pc_triggers_double_bus_fault() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    // Setup valid SSP = $0007_0000, but odd unaligned PC = $0000_1001
    bus.write_word_debug(0, 0x0007);
    bus.write_word_debug(2, 0x0000);
    bus.write_word_debug(4, 0x0000);
    bus.write_word_debug(6, 0x1001);

    let mut cpu = Cpu::new();
    cpu.reset(&mut bus.cpu_bus());

    // On physical M68000 silicon, unaligned PC at reset triggers an immediate Double Bus Fault
    assert!(
        cpu.state.is_halted(),
        "CPU must be halted on Double Bus Fault when reset PC vector is unaligned"
    );
    assert_eq!(cpu.state.instruction_pc(), 0x0000_1001);
    assert_eq!(cpu.state.pc(), 0x0000_1001);
}
