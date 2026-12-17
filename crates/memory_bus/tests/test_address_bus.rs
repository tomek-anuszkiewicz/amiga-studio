#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use memory_bus::BusResult;
use memory_bus::MemoryState;

#[test]
fn test_bus_result_methods() {
    let ready: BusResult<u16> = BusResult::Ready(0x1234);
    assert!(ready.is_ready());
    assert!(!ready.is_wait());
    assert_eq!(ready.unwrap_or(0xFFFF), 0x1234);

    let wait: BusResult<u16> = BusResult::WaitState;
    assert!(!wait.is_ready());
    assert!(wait.is_wait());
    assert_eq!(wait.unwrap_or(0xFFFF), 0xFFFF);
}

#[test]
fn test_address_bus_port_word_and_byte_accesses() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();

    let mut port = bus.cpu_bus();
    assert_eq!(port.write_word(0x002000, 0x1234), BusResult::Ready(()));
    assert_eq!(port.read_word(0x002000), BusResult::Ready(0x1234));
    assert_eq!(port.read_word_untimed(0x002000), 0x1234);
    assert_eq!(port.write_byte(0x002000, 0x56), BusResult::Ready(()));
    assert_eq!(port.read_byte(0x002000), BusResult::Ready(0x56));
}

#[test]
fn test_address_bus_port_arbitration_wait_states() {
    let mut bus = MemoryState::new();
    bus.map_chip_ram_to_low_memory();
    bus.chip_ram_blocked = true;

    {
        let mut port = bus.cpu_bus();
        assert_eq!(port.read_word(0x001000), BusResult::WaitState);
        assert_eq!(port.write_word(0x001000, 0xCAFE), BusResult::WaitState);
        assert_eq!(port.read_byte(0x001000), BusResult::WaitState);
        assert_eq!(port.write_byte(0x001000, 0x42), BusResult::WaitState);

        // Non-intrusive debug read ignores bus lock
        assert_eq!(port.read_word_untimed(0x001000), 0x0000);
    }

    // Unblocking restores Ready status
    bus.chip_ram_blocked = false;
    let mut port = bus.cpu_bus();
    assert_eq!(port.read_word(0x001000), BusResult::Ready(0x0000));
}
