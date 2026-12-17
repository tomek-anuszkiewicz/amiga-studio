#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Unit tests for Real-Time Clock space in PhysicalMemory
//!
//! Verifies that PhysicalMemory treats Bank 0xDC as open bus space (returning $FF)
//! with silent no-op writes, and verifies crate re-exports.

use physical_memory::{A500Config, PhysicalMemory, RtcModel, VideoStandard};

#[test]
fn test_rtc_open_bus_in_physical_memory() {
    let config = A500Config::standard_1mb(VideoStandard::Pal);
    let mut bus = PhysicalMemory::from_config(config);

    assert_eq!(bus.config.rtc(), RtcModel::Msm6242b);

    // In PhysicalMemory, Bank 0xDC space returns open bus $FF on all addresses
    assert_eq!(bus.read_byte_debug(0xDC0000), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0001), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0004), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0005), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC003C), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC003D), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0040), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC1000), 0xFF);

    // Writes are silent no-ops
    bus.write_byte_debug(0xDC0001, 0x05);
    assert_eq!(bus.read_byte_debug(0xDC0001), 0xFF);
}

#[test]
fn test_rtc_reexported_module_namespace() {
    // Verify that downstream callers can construct or type-check RtcMsm6242b
    // directly via physical_memory::rtc::RtcMsm6242b without depending directly on crate rtc
    let rtc_instance = physical_memory::rtc::RtcMsm6242b::new(physical_memory::RtcModel::Msm6242b);
    assert_eq!(rtc_instance.model, physical_memory::RtcModel::Msm6242b);
}

#[test]
fn test_memory_bus_with_bare_preset_has_open_bus_rtc() {
    let config = A500Config::bare_512k(VideoStandard::Pal);
    let bus = PhysicalMemory::from_config(config);

    assert!(bus.slow_ram.is_none());
    assert!(bus.fast_ram.is_none());

    // Reading RTC area ($DC0000..$DC003F) on bare A500 returns open bus $FF on both even and odd bytes
    assert_eq!(bus.read_byte_debug(0xDC0000), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0001), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0004), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0005), 0xFF);
}

#[test]
fn test_memory_bus_with_standard_1mb_has_rtc_bank() {
    let config = A500Config::standard_1mb(VideoStandard::Pal);
    let mut bus = PhysicalMemory::from_config(config);

    assert!(bus.slow_ram.is_some());
    assert!(bus.fast_ram.is_none());
    assert_eq!(
        bus.bank_handler(0xDC).bank,
        physical_memory::MemoryBank::Rtc
    );

    // In PhysicalMemory, RTC addresses return floating open bus $FF
    assert_eq!(bus.read_byte_debug(0xDC0000), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0001), 0xFF);
    assert_eq!(bus.read_byte_debug(0xDC0005), 0xFF);

    // Writes to unhandled peripheral space are silent no-ops
    bus.write_byte_debug(0xDC0001, 0x09);
    assert_eq!(bus.read_byte_debug(0xDC0001), 0xFF);
}
