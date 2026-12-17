#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Unit tests for Amiga 500 memory bank presets and topology builders

use config::{A500Config, A500Preset, VideoStandard};
use memory_bus::BankKind;
use memory_bus::{
    build_bank_map, build_preset_bank_map, get_preset_bank_map, BANK_MAP_BARE, BANK_MAP_EXPANDED,
    BANK_MAP_STANDARD,
};

#[test]
fn test_bare_512k_preset_topology() {
    let map = build_preset_bank_map(A500Preset::Bare512k);

    // Chip RAM at banks 0x00..=0x07 (512 KB)
    for b in 0x00..=0x07 {
        assert_eq!(map[b].bank, BankKind::ChipRam);
    }

    // Unmapped banks before the CIA qualification range (0x08..=0x9F)
    assert_eq!(map[0x08].bank, BankKind::OpenBus);
    assert_eq!(map[0x20].bank, BankKind::OpenBus); // Fast RAM unmapped in bare 512k

    // CIA classification covers banks 0xA0..=0xBF.
    assert_eq!(map[0xBF].bank, BankKind::Cia);

    // Slow RAM unmapped in bare 512k (0xC0..=0xC7)
    assert_eq!(map[0xC0].bank, BankKind::OpenBus);

    // RTC unmapped in bare 512k
    assert_eq!(map[0xDC].bank, BankKind::OpenBus);

    // Custom chips at 0xDE..=0xDF
    assert_eq!(map[0xDF].bank, BankKind::CustomChips);

    // Kickstart ROM at 0xF8..=0xFF (512 KB address space)
    for b in 0xF8..=0xFF {
        assert_eq!(map[b].bank, BankKind::KickstartRom);
    }
}

#[test]
fn test_standard_1mb_preset_topology() {
    let map = build_preset_bank_map(A500Preset::Standard1Mb);

    // Chip RAM at banks 0x00..=0x07 (512 KB)
    for b in 0x00..=0x07 {
        assert_eq!(map[b].bank, BankKind::ChipRam);
    }

    // Slow RAM at 0xC0..=0xC7 (512 KB trapdoor expansion)
    for b in 0xC0..=0xC7 {
        assert_eq!(map[b].bank, BankKind::SlowRam);
    }

    // RTC at bank 0xDC
    assert_eq!(map[0xDC].bank, BankKind::Rtc);

    // Fast RAM remains open bus in standard 1MB
    assert_eq!(map[0x20].bank, BankKind::OpenBus);
}

#[test]
fn test_expanded_power_user_preset_topology() {
    let map = build_preset_bank_map(A500Preset::ExpandedPowerUser);

    // Fast RAM at 0x20..=0x5F (4 MB auto-config)
    for b in 0x20..=0x5F {
        assert_eq!(map[b].bank, BankKind::FastRam);
    }

    // Slow RAM active
    assert_eq!(map[0xC0].bank, BankKind::SlowRam);

    // RTC active
    assert_eq!(map[0xDC].bank, BankKind::Rtc);
}

#[test]
fn test_static_preset_dispatch_references() {
    assert_eq!(get_preset_bank_map(A500Preset::Bare512k), &BANK_MAP_BARE);
    assert_eq!(
        get_preset_bank_map(A500Preset::Standard1Mb),
        &BANK_MAP_STANDARD
    );
    assert_eq!(
        get_preset_bank_map(A500Preset::ExpandedPowerUser),
        &BANK_MAP_EXPANDED
    );

    let config = A500Config::from_preset(A500Preset::Standard1Mb, VideoStandard::Pal);
    let map = build_bank_map(&config);
    assert_eq!(map[0xC0].bank, BankKind::SlowRam);
}

#[test]
fn gary_device_banks_cover_every_preset() {
    for preset in [
        A500Preset::Bare512k,
        A500Preset::Standard1Mb,
        A500Preset::ExpandedPowerUser,
    ] {
        let map = build_preset_bank_map(preset);
        for bank in 0xa0..=0xbf {
            assert_eq!(map[bank].bank, BankKind::Cia, "{preset:?} bank {bank:02x}");
        }
        for bank in [0xde, 0xdf] {
            assert_eq!(
                map[bank].bank,
                BankKind::CustomChips,
                "{preset:?} bank {bank:02x}"
            );
        }
    }
}

#[test]
fn test_256_entry_bank_map() {
    use memory_bus::MemoryState;

    // 1. Standard 1MB config
    let mut bus = MemoryState::new();
    // At startup, low-memory overlay is active: banks 0..=7 point to Kickstart ROM
    for b in 0..=7 {
        assert_eq!(bus.bank_handler(b), BankKind::KickstartRom);
    }
    // Disengage overlay to restore physical Chip RAM map
    bus.map_chip_ram_to_low_memory();
    for b in 0..=7 {
        assert_eq!(bus.bank_handler(b), BankKind::ChipRam);
    }
    // Extended Chip: 8..=15 are OpenBus on 512k baseline
    for b in 8..=15 {
        assert_eq!(bus.bank_handler(b), BankKind::OpenBus);
    }
    // CIA bank: 0xBF
    assert_eq!(bus.bank_handler(0xBF), BankKind::Cia);
    // Slow RAM: 0xC0..=0xC7
    for b in 0xC0..=0xC7 {
        assert_eq!(bus.bank_handler(b), BankKind::SlowRam);
    }
    // RTC bank: 0xDC
    assert_eq!(bus.bank_handler(0xDC), BankKind::Rtc);
    // Custom chips: 0xDF
    assert_eq!(bus.bank_handler(0xDF), BankKind::CustomChips);
    // Kickstart ROM: 0xF8..=0xFF
    for b in 0xF8..=0xFF {
        assert_eq!(bus.bank_handler(b), BankKind::KickstartRom);
    }

    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| bus.bank_handler(bank)),
        memory_bus::BANK_MAP_STANDARD
    );

    // 2. Bare 512k config: SlowRam and RTC become OpenBus
    let mut bare_bus = MemoryState::from_config(A500Config::bare_512k(VideoStandard::Pal));
    bare_bus.map_chip_ram_to_low_memory();
    for b in 0xC0..=0xC7 {
        assert_eq!(bare_bus.bank_handler(b), BankKind::OpenBus);
    }
    assert_eq!(bare_bus.bank_handler(0xDC), BankKind::OpenBus);
    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| bare_bus.bank_handler(bank)),
        memory_bus::BANK_MAP_BARE
    );

    // 3. Expanded config: Fast RAM occupies 0x20..=0x5F
    let mut exp_bus = MemoryState::from_config(A500Config::expanded_power_user(VideoStandard::Pal));
    exp_bus.map_chip_ram_to_low_memory();
    assert_eq!(memory_bus::MAX_FAST_RAM_SIZE, 4 * 1024 * 1024);
    assert_eq!(
        exp_bus.fast_ram.as_ref().unwrap().len(),
        memory_bus::MAX_FAST_RAM_SIZE
    );
    for b in 0x20..=0x5F {
        assert_eq!(exp_bus.bank_handler(b), BankKind::FastRam);
    }
    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| exp_bus.bank_handler(bank)),
        memory_bus::BANK_MAP_EXPANDED
    );
}
