#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::MemoryCycle;

use physical_memory::{BusResult, MemoryBank, PhysicalMemory};

#[test]
fn test_bank_map_classification() {
    let bus = PhysicalMemory::new();

    // Verify bank classifications across 24-bit physical address space
    assert_eq!(bus.bank_map[0x00].bank, MemoryBank::KickstartRom); // Default overlay
    assert_eq!(bus.bank_map[0x20].bank, MemoryBank::OpenBus);
    assert_eq!(bus.bank_map[0xC0].bank, MemoryBank::SlowRam);
    assert_eq!(bus.bank_map[0xDF].bank, MemoryBank::CustomChips);
    assert_eq!(bus.bank_map[0xBF].bank, MemoryBank::Cia);
    assert_eq!(bus.bank_map[0xFC].bank, MemoryBank::KickstartRom);
}

#[test]
fn test_open_bus_floating_lines() {
    let bus = PhysicalMemory::new();

    // Standard unmapped memory addresses float high ($FF for byte, $FFFF for word)
    assert_eq!(bus.read_byte_debug(0x200000), 0xFF);
    assert_eq!(bus.read_word_debug(0x200000), 0xFFFF);
    assert_eq!(bus.read_byte_debug(0x500000), 0xFF);
    assert_eq!(bus.read_word_debug(0x500000), 0xFFFF);
}

#[test]
fn test_boot_overlay_mechanics() {
    let mut bus = PhysicalMemory::new();

    // Inject custom Kickstart ROM signature
    let mut rom = vec![0x00; 256 * 1024];
    rom[0] = 0x11;
    rom[1] = 0x22;
    bus.write_bytes_debug(0xF80000, &rom).unwrap();

    // Initial state: overlay is engaged
    assert!(bus.is_low_memory_overlay_active());
    assert_eq!(bus.read_word_debug(0x000000), 0x1122);

    // Disengage overlay via map_chip_ram_to_low_memory
    bus.map_chip_ram_to_low_memory();
    assert!(!bus.is_low_memory_overlay_active());

    // Address $000000 now accesses physical Chip RAM
    let _ = bus.next_cck().write_word(0x000000, 0x9988);
    assert_eq!(bus.read_word_debug(0x000000), 0x9988);

    // Re-engage overlay
    bus.map_kickstart_to_low_memory();
    assert!(bus.is_low_memory_overlay_active());
    assert_eq!(bus.read_word_debug(0x000000), 0x1122);
}

#[test]
fn test_chip_ram_bounds_and_open_bus() {
    let mut bus = PhysicalMemory::new();
    bus.map_chip_ram_to_low_memory();

    // Write at physical Chip RAM offset $1000
    assert_eq!(
        bus.next_cck().write_word(0x001000, 0x55AA),
        BusResult::Ready(())
    );
    assert_eq!(bus.next_cck().read_word(0x001000), BusResult::Ready(0x55AA));

    // Beyond 512KB ($080000..$1FFFFF, bank 0x08+), standard unexpanded machine has open bus
    assert_eq!(bus.next_cck().read_word(0x081000), BusResult::Ready(0xFFFF));
}

#[test]
fn test_bank_handler_mapping_cleanliness() {
    let bus = PhysicalMemory::new();
    assert_eq!(bus.bank_map[0x00].bank, MemoryBank::KickstartRom);
    assert_eq!(bus.bank_map[0xDF].bank, MemoryBank::CustomChips);
    assert_eq!(bus.bank_map[0xBF].bank, MemoryBank::Cia);
}

#[test]
fn test_bank_handler_direct_method_pointer_dispatch() {
    let mut bus = PhysicalMemory::new();
    bus.map_chip_ram_to_low_memory();

    // Directly invoke write and read handler pointers from bank_map
    let chip_handler = bus.bank_map[0x00];
    assert_eq!(
        (chip_handler.write_byte)(&mut bus, 0x000100, 0x42),
        physical_memory::BusResult::Ready(())
    );
    bus.set_cck(1);
    let val = (chip_handler.read_byte)(&mut bus, 0x000100);
    assert_eq!(val, physical_memory::BusResult::Ready(0x42));

    // Verify through normal bus read
    assert_eq!(bus.read_byte_debug(0x000100), 0x42);
}

#[test]
fn test_chip_ram_contention_and_fast_ram_immunity() {
    let mut bus = PhysicalMemory::new();
    bus.map_chip_ram_to_low_memory();

    // Initial unlocked state: Chip RAM accesses return Ready
    assert_eq!(
        bus.next_cck().write_word(0x001000, 0xCAFE),
        BusResult::Ready(())
    );
    assert_eq!(bus.next_cck().read_word(0x001000), BusResult::Ready(0xCAFE));

    // Lock Chip RAM (simulating Agnus/Blitter DMA channel activity)
    bus.chip_ram_blocked = true;
    assert!(bus.chip_ram_blocked);

    // Chip RAM and Slow RAM accesses stall with WaitState
    assert_eq!(bus.next_cck().read_word(0x001000), BusResult::WaitState);
    assert_eq!(
        bus.next_cck().write_word(0x001000, 0x1234),
        BusResult::WaitState
    );
    assert_eq!(bus.next_cck().read_byte(0x001000), BusResult::WaitState);
    assert_eq!(
        bus.next_cck().write_byte(0x001000, 0x12),
        BusResult::WaitState
    );
    assert_eq!(bus.next_cck().read_word(0xC00000), BusResult::WaitState);

    // Fast RAM is completely immune to Chip RAM contention
    assert_eq!(bus.next_cck().read_word(0x200000), BusResult::Ready(0xFFFF));

    // Unlock Chip RAM -> transfers resume
    bus.chip_ram_blocked = false;
    assert!(!bus.chip_ram_blocked);
    assert_eq!(bus.next_cck().read_word(0x001000), BusResult::Ready(0xCAFE));
}
