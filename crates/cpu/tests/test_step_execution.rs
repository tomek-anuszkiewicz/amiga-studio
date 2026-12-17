#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::Cpu;
use memory_bus::BusResult;
use memory_bus::MemoryState;

#[test]
fn test_cck_unblocked_read_cycle() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();
    bus.write_word_debug(0x002000, 0x55AA);

    let mut cpu = Cpu::new();
    cpu.state.micro_mut().ea_addr = 0x002000;

    // CCK1 step: initiates bus read
    let res1 = cpu.step_bus_read_src_word(&mut bus.cpu_bus());
    assert_eq!(res1, BusResult::Ready(()));
    assert_eq!(cpu.state.micro().source as u16, 0x55AA);
}

#[test]
fn test_cck_read_contention_stall_at_cck1() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();
    bus.write_word_debug(0x002000, 0x1234);

    let mut cpu = Cpu::new();
    cpu.state.micro_mut().ea_addr = 0x002000;

    // Agnus DMA occupies Chip RAM
    bus.chip_ram_blocked = true;

    // 1st attempt: CCK1 blocked by DMA -> WaitState
    let res1 = cpu.step_bus_read_src_word(&mut bus.cpu_bus());
    assert_eq!(res1, BusResult::WaitState);

    // 2nd attempt: still blocked -> WaitState
    let res2 = cpu.step_bus_read_src_word(&mut bus.cpu_bus());
    assert_eq!(res2, BusResult::WaitState);

    // Agnus frees bus
    bus.chip_ram_blocked = false;

    // 3rd attempt: CCK1 unblocked -> Ready
    let res3 = cpu.step_bus_read_src_word(&mut bus.cpu_bus());
    assert_eq!(res3, BusResult::Ready(()));
    assert_eq!(cpu.state.micro().source as u16, 0x1234);
}

#[test]
fn test_cck_write_contention_stall_at_cck2() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    let mut cpu = Cpu::new();
    cpu.state.micro_mut().ea_addr = 0x003000;
    cpu.state.micro_mut().destination = 0xABCD;

    // Agnus DMA grabs Chip RAM before CCK2 commit
    bus.chip_ram_blocked = true;

    // CCK2: Gary withholds _DTACK -> CPU stalls at CCK2
    let res2 = cpu.step_bus_write_dst_word(&mut bus.cpu_bus());
    assert_eq!(res2, BusResult::WaitState);

    // Bus freed
    bus.chip_ram_blocked = false;

    // CCK2 retry: write commits to memory
    let res3 = cpu.step_bus_write_dst_word(&mut bus.cpu_bus());
    assert_eq!(res3, BusResult::Ready(()));

    // Verify written data
    assert_eq!(bus.read_word_debug(0x003000), 0xABCD);
}
