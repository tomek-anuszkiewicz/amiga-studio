//! Check the private storage handlers and static preset tables directly.

use crate::presets::{
    build_preset_bank_map, get_preset_bank_map, BANK_MAP_BARE, BANK_MAP_EXPANDED, BANK_MAP_STANDARD,
};
use crate::{A500Config, A500Preset, BankKind, BusResult, MemoryState, VideoStandard};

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
    let map = get_preset_bank_map(config.active_preset());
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
fn preset_storage_maps_match_all_static_entries_after_removing_the_overlay() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| bus.bank_handler(bank)),
        BANK_MAP_STANDARD
    );

    let mut bare_bus = MemoryState::from_config(A500Config::bare_512k(VideoStandard::Pal));
    bare_bus.map_chip_ram_to_low_memory();

    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| bare_bus.bank_handler(bank)),
        BANK_MAP_BARE
    );

    let mut exp_bus = MemoryState::from_config(A500Config::expanded_power_user(VideoStandard::Pal));
    exp_bus.map_chip_ram_to_low_memory();

    assert_eq!(
        std::array::from_fn::<_, 256, _>(|bank| exp_bus.bank_handler(bank)),
        BANK_MAP_EXPANDED
    );
}

#[test]
fn test_bank_handler_direct_method_pointer_dispatch() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    // Directly invoke write and read handler pointers from the selected physical bank
    let chip_handler = bus.bank_handler(0x00);
    assert_eq!(
        (chip_handler.write_byte)(&mut bus, 0x000100, 0x42),
        BusResult::Ready(())
    );
    let val = (chip_handler.read_byte)(&mut bus, 0x000100);
    assert_eq!(val, BusResult::Ready(0x42));

    // Verify through normal bus read
    assert_eq!(bus.read_byte_debug(0x000100), 0x42);
}
