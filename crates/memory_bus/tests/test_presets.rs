#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Unit tests for Amiga 500 memory bank presets and topology builders

use config::{A500Config, VideoStandard};
use memory_bus::{BankKind, MemoryState};

#[test]
fn test_256_entry_bank_map() {
    // 1. Standard 1MB config
    let mut bus = MemoryState::new();
    // At startup, low-memory overlay is active: banks 0..=7 point to Kickstart ROM
    for b in 0..=7 {
        assert_eq!(bus.bank_kind(b), BankKind::KickstartRom);
    }
    // Disengage overlay to restore physical Chip RAM map
    bus.map_chip_ram_to_low_memory();
    for b in 0..=7 {
        assert_eq!(bus.bank_kind(b), BankKind::ChipRam);
    }
    // Extended Chip: 8..=15 are OpenBus on 512k baseline
    for b in 8..=15 {
        assert_eq!(bus.bank_kind(b), BankKind::OpenBus);
    }
    // CIA bank: 0xBF
    assert_eq!(bus.bank_kind(0xBF), BankKind::Cia);
    // Slow RAM: 0xC0..=0xC7
    for b in 0xC0..=0xC7 {
        assert_eq!(bus.bank_kind(b), BankKind::SlowRam);
    }
    // RTC bank: 0xDC
    assert_eq!(bus.bank_kind(0xDC), BankKind::Rtc);
    // Custom chips: 0xDF
    assert_eq!(bus.bank_kind(0xDF), BankKind::CustomChips);
    // Kickstart ROM: 0xF8..=0xFF
    for b in 0xF8..=0xFF {
        assert_eq!(bus.bank_kind(b), BankKind::KickstartRom);
    }

    // 2. Bare 512k config: SlowRam and RTC become OpenBus
    let mut bare_bus = MemoryState::from_config(A500Config::bare_512k(VideoStandard::Pal));
    bare_bus.map_chip_ram_to_low_memory();
    for b in 0xC0..=0xC7 {
        assert_eq!(bare_bus.bank_kind(b), BankKind::OpenBus);
    }
    assert_eq!(bare_bus.bank_kind(0xDC), BankKind::OpenBus);
    // 3. Expanded config: Fast RAM occupies 0x20..=0x5F
    let mut exp_bus = MemoryState::from_config(A500Config::expanded_power_user(VideoStandard::Pal));
    exp_bus.map_chip_ram_to_low_memory();
    assert_eq!(memory_bus::MAX_FAST_RAM_SIZE, 4 * 1024 * 1024);
    assert_eq!(
        exp_bus.fast_ram.as_ref().unwrap().len(),
        memory_bus::MAX_FAST_RAM_SIZE
    );
    for b in 0x20..=0x5F {
        assert_eq!(exp_bus.bank_kind(b), BankKind::FastRam);
    }
}
