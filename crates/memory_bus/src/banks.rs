//! CPU operations bound to each motherboard bank.

use crate::storage_banks::{
    CHIP_RAM_HANDLER, FAST_RAM_HANDLER, KICKSTART_ROM_HANDLER, SLOW_RAM_HANDLER,
};
use crate::MachineBus;
use crate::{BankKind, MemoryState};
use config::address_map::{CHIP_BANK_FIRST, CHIP_BANK_LAST, MEMORY_BANK_COUNT};
use config::cpu_bus::BusResult;
use config::{MASK_CUSTOM_REG_OFFSET, OPEN_BUS_BYTE, OPEN_BUS_WORD};

/// The attempted transfer and whether any wait came from shared-bus contention.
type Transfer<T> = (BusResult<T>, bool);
type Read<T> = fn(&mut MachineBus, u32) -> Transfer<T>;
type Write<T> = fn(&mut MachineBus, u32, T) -> Transfer<()>;

/// One bank's CPU operations. Addresses passed to a handler are 24-bit physical addresses.
#[derive(Debug, Clone, Copy)]
pub struct MemoryBank {
    pub kind: BankKind,
    pub read_byte: Read<u8>,
    pub read_word: Read<u16>,
    pub write_byte: Write<u8>,
    pub write_tas_byte: Write<u8>,
    pub write_word: Write<u16>,
    pub read_word_debug: fn(&MachineBus, u32) -> u16,
}

/// The live routing table for the entire CPU address space.
pub type MemoryBanks = [MemoryBank; MEMORY_BANK_COUNT];

/// Binds the installed banks to live operations using the current preset and overlay.
pub fn build_memory_banks(memory: &MemoryState) -> MemoryBanks {
    std::array::from_fn(|bank| match memory.bank_handler(bank).bank {
        BankKind::ChipRam => CHIP_RAM,
        BankKind::FastRam => FAST_RAM,
        BankKind::SlowRam => SLOW_RAM,
        BankKind::KickstartRom => KICKSTART_ROM,
        BankKind::Cia => CIA,
        BankKind::Rtc => RTC,
        BankKind::CustomChips => CUSTOM,
        BankKind::OpenBus => OPEN_BUS,
    })
}

impl MachineBus {
    /// Updates both CPU routing and the physical view of the low-memory overlay.
    pub fn set_boot_overlay(&mut self, enabled: bool) {
        let handler = if enabled {
            self.memory.map_kickstart_to_low_memory();
            KICKSTART_ROM
        } else {
            self.memory.map_chip_ram_to_low_memory();
            CHIP_RAM
        };
        self.banks[CHIP_BANK_FIRST as usize..=CHIP_BANK_LAST as usize].fill(handler);
    }
}

fn shared<T>(result: BusResult<T>) -> Transfer<T> {
    let waiting = result.is_wait();
    (result, waiting)
}

fn discard_shared_tas(bus: &mut MachineBus, _: u32, _: u8) -> Transfer<()> {
    if bus.memory.chip_ram_blocked {
        (BusResult::WaitState, true)
    } else {
        (BusResult::Ready(()), false)
    }
}

const OPEN_BUS: MemoryBank = MemoryBank {
    kind: BankKind::OpenBus,
    read_byte: |_, _| (BusResult::Ready(OPEN_BUS_BYTE), false),
    read_word: |_, _| (BusResult::Ready(OPEN_BUS_WORD), false),
    write_byte: |_, _, _| (BusResult::Ready(()), false),
    write_tas_byte: |_, _, _| (BusResult::Ready(()), false),
    write_word: |_, _, _| (BusResult::Ready(()), false),
    read_word_debug: |_, _| OPEN_BUS_WORD,
};

const CHIP_RAM: MemoryBank = MemoryBank {
    kind: BankKind::ChipRam,
    read_byte: |bus, address| shared((CHIP_RAM_HANDLER.read_byte)(&mut bus.memory, address)),
    read_word: |bus, address| shared((CHIP_RAM_HANDLER.read_word)(&mut bus.memory, address)),
    write_byte: |bus, address, value| {
        shared((CHIP_RAM_HANDLER.write_byte)(
            &mut bus.memory,
            address,
            value,
        ))
    },
    write_word: |bus, address, value| {
        shared((CHIP_RAM_HANDLER.write_word)(
            &mut bus.memory,
            address,
            value,
        ))
    },
    read_word_debug: |bus, address| (CHIP_RAM_HANDLER.read_word_debug)(&bus.memory, address),
    write_tas_byte: discard_shared_tas,
};

const SLOW_RAM: MemoryBank = MemoryBank {
    kind: BankKind::SlowRam,
    read_byte: |bus, address| shared((SLOW_RAM_HANDLER.read_byte)(&mut bus.memory, address)),
    read_word: |bus, address| shared((SLOW_RAM_HANDLER.read_word)(&mut bus.memory, address)),
    write_byte: |bus, address, value| {
        shared((SLOW_RAM_HANDLER.write_byte)(
            &mut bus.memory,
            address,
            value,
        ))
    },
    write_word: |bus, address, value| {
        shared((SLOW_RAM_HANDLER.write_word)(
            &mut bus.memory,
            address,
            value,
        ))
    },
    read_word_debug: |bus, address| (SLOW_RAM_HANDLER.read_word_debug)(&bus.memory, address),
    write_tas_byte: discard_shared_tas,
};

const FAST_RAM: MemoryBank = MemoryBank {
    kind: BankKind::FastRam,
    read_byte: |bus, address| {
        (
            (FAST_RAM_HANDLER.read_byte)(&mut bus.memory, address),
            false,
        )
    },
    read_word: |bus, address| {
        (
            (FAST_RAM_HANDLER.read_word)(&mut bus.memory, address),
            false,
        )
    },
    write_byte: |bus, address, value| {
        (
            (FAST_RAM_HANDLER.write_byte)(&mut bus.memory, address, value),
            false,
        )
    },
    write_word: |bus, address, value| {
        (
            (FAST_RAM_HANDLER.write_word)(&mut bus.memory, address, value),
            false,
        )
    },
    read_word_debug: |bus, address| (FAST_RAM_HANDLER.read_word_debug)(&bus.memory, address),
    write_tas_byte: |bus, address, value| {
        (
            (FAST_RAM_HANDLER.write_byte)(&mut bus.memory, address, value),
            false,
        )
    },
};

const KICKSTART_ROM: MemoryBank = MemoryBank {
    kind: BankKind::KickstartRom,
    read_byte: |bus, address| {
        (
            (KICKSTART_ROM_HANDLER.read_byte)(&mut bus.memory, address),
            false,
        )
    },
    read_word: |bus, address| {
        (
            (KICKSTART_ROM_HANDLER.read_word)(&mut bus.memory, address),
            false,
        )
    },
    read_word_debug: |bus, address| (KICKSTART_ROM_HANDLER.read_word_debug)(&bus.memory, address),
    ..OPEN_BUS
};

const CIA: MemoryBank = MemoryBank {
    kind: BankKind::Cia,
    read_byte: |bus, address| (bus.read_cia_byte(address), false),
    read_word: |bus, address| (bus.read_cia_word(address), false),
    write_byte: |bus, address, value| (bus.write_cia_byte(address, value), false),
    write_tas_byte: |bus, address, value| (bus.write_cia_byte(address, value), false),
    write_word: |bus, address, value| (bus.write_cia_word(address, value), false),
    read_word_debug: |bus, address| bus.read_cia_word_debug(address),
};

const RTC: MemoryBank = MemoryBank {
    kind: BankKind::Rtc,
    read_byte: |bus, address| (BusResult::Ready(read_rtc_byte(bus, address)), false),
    read_word: |bus, address| (BusResult::Ready(read_rtc_word(bus, address)), false),
    write_byte: store_rtc_byte,
    write_tas_byte: store_rtc_byte,
    write_word: |bus, address, value| {
        let [high, low] = value.to_be_bytes();
        write_rtc_byte(bus, address, high);
        write_rtc_byte(bus, address.wrapping_add(1), low);
        (BusResult::Ready(()), false)
    },
    read_word_debug: read_rtc_word,
};

fn read_rtc_byte(bus: &MachineBus, address: u32) -> u8 {
    if (MachineBus::RTC_START..=MachineBus::RTC_END).contains(&address) {
        bus.rtc.read_byte(address)
    } else {
        OPEN_BUS_BYTE
    }
}

fn read_rtc_word(bus: &MachineBus, address: u32) -> u16 {
    u16::from_be_bytes([
        read_rtc_byte(bus, address),
        read_rtc_byte(bus, address.wrapping_add(1)),
    ])
}

fn write_rtc_byte(bus: &mut MachineBus, address: u32, value: u8) {
    if (MachineBus::RTC_START..=MachineBus::RTC_END).contains(&address) {
        bus.rtc.write_byte(address, value);
    }
}

fn store_rtc_byte(bus: &mut MachineBus, address: u32, value: u8) -> Transfer<()> {
    write_rtc_byte(bus, address, value);
    (BusResult::Ready(()), false)
}

const CUSTOM: MemoryBank = MemoryBank {
    kind: BankKind::CustomChips,
    read_byte: |bus, address| {
        if bus.memory.chip_ram_blocked {
            return (BusResult::WaitState, true);
        }
        let bytes = bus.read_custom_word(custom_offset(address)).to_be_bytes();
        (BusResult::Ready(bytes[(address & 1) as usize]), false)
    },
    read_word: |bus, address| {
        if bus.memory.chip_ram_blocked {
            return (BusResult::WaitState, true);
        }
        (
            BusResult::Ready(bus.read_custom_word(custom_offset(address))),
            false,
        )
    },
    write_byte: write_custom_byte,
    write_tas_byte: write_custom_byte,
    write_word: |bus, address, value| {
        let waiting = bus.memory.chip_ram_blocked;
        let result = if waiting || !bus.write_custom_word(custom_offset(address), value) {
            BusResult::WaitState
        } else {
            BusResult::Ready(())
        };
        (result, waiting)
    },
    read_word_debug: |bus, address| bus.read_custom_word_debug(custom_offset(address)),
};

fn write_custom_byte(bus: &mut MachineBus, address: u32, value: u8) -> Transfer<()> {
    let waiting = bus.memory.chip_ram_blocked;
    // Register queues can stall the CPU without asserting a shared-bus request.
    let result = if waiting || !bus.write_custom_byte(address, value) {
        BusResult::WaitState
    } else {
        BusResult::Ready(())
    };
    (result, waiting)
}

fn custom_offset(address: u32) -> u16 {
    address as u16 & MASK_CUSTOM_REG_OFFSET
}
