//! Complete 24-bit physical memory map, address decoders, and hardware quirks
//!
//! Dispatches memory banks using a 256-entry table
//! of direct function pointers to bank read/write handler methods.

use crate::MemoryState;
use config::cpu_bus::BusResult;
use config::{OPEN_BUS_BYTE, OPEN_BUS_WORD};

const FAST_RAM_BASE: u32 = 0x200000;
const SLOW_RAM_BASE: u32 = 0xC00000;

/// Classification of a 64 KB physical memory bank
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankKind {
    /// Chip RAM ($000000-$07FFFF)
    ChipRam,
    /// Auto-Config Fast RAM expansion ($200000-$9FFFFF)
    FastRam,
    /// CIA-A and CIA-B peripheral registers ($BF0000-$BFFFFF)
    Cia,
    /// Slow / Trapdoor RAM ($C00000-$C7FFFF)
    SlowRam,
    /// Real-Time Clock ($DC0000-$DC003F)
    Rtc,
    /// Custom Chip Registers ($DF0000-$DFFFFF, active at $DFF000-$DFFFFE)
    CustomChips,
    /// Kickstart ROM ($F80000-$FFFFFF)
    KickstartRom,
    /// Unmapped floating open bus (returns $FF / $FFFF)
    OpenBus,
}

/// Function pointer signature for an 8-bit memory bank read handler
pub type BankReadByteFn = fn(&mut MemoryState, u32) -> BusResult<u8>;

/// Function pointer signature for an 8-bit memory bank write handler
pub type BankWriteByteFn = fn(&mut MemoryState, u32, u8) -> BusResult<()>;

/// Function pointer signature for a 16-bit memory bank read handler
pub type BankReadWordFn = fn(&mut MemoryState, u32) -> BusResult<u16>;

/// Function pointer signature for a 16-bit memory bank write handler
pub type BankWriteWordFn = fn(&mut MemoryState, u32, u16) -> BusResult<()>;

/// Function pointer signature for an uncontended debug 8-bit memory bank read handler
pub type BankReadByteDebugFn = fn(&MemoryState, u32) -> u8;

/// Function pointer signature for an uncontended debug 8-bit memory bank write handler
pub type BankWriteByteDebugFn = fn(&mut MemoryState, u32, u8);

/// Function pointer signature for an uncontended debug 16-bit memory bank read handler
pub type BankReadWordDebugFn = fn(&MemoryState, u32) -> u16;

/// Function pointer signature for an uncontended debug 16-bit memory bank write handler
pub type BankWriteWordDebugFn = fn(&mut MemoryState, u32, u16);

/// Memory bank handler containing method pointers for direct dispatch
#[derive(Clone, Copy)]
pub struct StorageBank {
    pub bank: BankKind,
    pub read_byte: BankReadByteFn,
    pub write_byte: BankWriteByteFn,
    pub read_word: BankReadWordFn,
    pub write_word: BankWriteWordFn,
    pub read_byte_debug: BankReadByteDebugFn,
    pub write_byte_debug: BankWriteByteDebugFn,
    pub read_word_debug: BankReadWordDebugFn,
    pub write_word_debug: BankWriteWordDebugFn,
}

impl PartialEq for StorageBank {
    fn eq(&self, other: &Self) -> bool {
        self.bank == other.bank
    }
}

impl Eq for StorageBank {}

impl std::fmt::Debug for StorageBank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StorageBank({:?})", self.bank)
    }
}

impl Default for StorageBank {
    fn default() -> Self {
        OPEN_BUS_HANDLER
    }
}

impl PartialEq<BankKind> for StorageBank {
    fn eq(&self, other: &BankKind) -> bool {
        self.bank == *other
    }
}

impl PartialEq<StorageBank> for BankKind {
    fn eq(&self, other: &StorageBank) -> bool {
        *self == other.bank
    }
}

fn read_chip_ram(bus: &mut MemoryState, addr: u32) -> BusResult<u8> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        BusResult::Ready(bus.chip_ram[addr as usize])
    }
}

fn read_chip_ram_word(bus: &mut MemoryState, addr: u32) -> BusResult<u16> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        BusResult::Ready(bus.read_chip_word_debug(addr))
    }
}

fn write_chip_ram(bus: &mut MemoryState, addr: u32, val: u8) -> BusResult<()> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        bus.chip_ram[addr as usize] = val;
        BusResult::Ready(())
    }
}

fn write_chip_ram_word(bus: &mut MemoryState, addr: u32, val: u16) -> BusResult<()> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        bus.write_chip_word_debug(addr, val);
        BusResult::Ready(())
    }
}

fn read_fast_ram_internal(bus: &MemoryState, addr: u32) -> u8 {
    if let Some(fast_ram) = &bus.fast_ram {
        let offset = (addr - FAST_RAM_BASE) as usize;
        fast_ram[offset]
    } else {
        OPEN_BUS_BYTE
    }
}

fn read_fast_ram_debug(bus: &MemoryState, addr: u32) -> u8 {
    read_fast_ram_internal(bus, addr)
}

fn read_fast_ram_word_internal(bus: &MemoryState, addr: u32) -> u16 {
    if let Some(fast_ram) = &bus.fast_ram {
        let offset = (addr - FAST_RAM_BASE) as usize;
        u16::from_be_bytes([fast_ram[offset], fast_ram[offset + 1]])
    } else {
        OPEN_BUS_WORD
    }
}

fn read_fast_ram_word_debug(bus: &MemoryState, addr: u32) -> u16 {
    read_fast_ram_word_internal(bus, addr)
}

fn write_fast_ram_internal(bus: &mut MemoryState, addr: u32, val: u8) {
    if let Some(fast_ram) = &mut bus.fast_ram {
        let offset = (addr - FAST_RAM_BASE) as usize;
        fast_ram[offset] = val;
    }
}

fn write_fast_ram_debug(bus: &mut MemoryState, addr: u32, val: u8) {
    write_fast_ram_internal(bus, addr, val);
}

fn write_fast_ram_word_internal(bus: &mut MemoryState, addr: u32, val: u16) {
    if let Some(fast_ram) = &mut bus.fast_ram {
        let offset = (addr - FAST_RAM_BASE) as usize;
        let bytes = val.to_be_bytes();
        fast_ram[offset] = bytes[0];
        fast_ram[offset + 1] = bytes[1];
    }
}

fn write_fast_ram_word_debug(bus: &mut MemoryState, addr: u32, val: u16) {
    write_fast_ram_word_internal(bus, addr, val);
}

fn read_fast_ram(bus: &mut MemoryState, addr: u32) -> BusResult<u8> {
    BusResult::Ready(read_fast_ram_internal(bus, addr))
}

fn read_fast_ram_word(bus: &mut MemoryState, addr: u32) -> BusResult<u16> {
    BusResult::Ready(read_fast_ram_word_internal(bus, addr))
}

fn write_fast_ram(bus: &mut MemoryState, addr: u32, val: u8) -> BusResult<()> {
    write_fast_ram_internal(bus, addr, val);
    BusResult::Ready(())
}

fn write_fast_ram_word(bus: &mut MemoryState, addr: u32, val: u16) -> BusResult<()> {
    write_fast_ram_word_internal(bus, addr, val);
    BusResult::Ready(())
}

fn read_slow_ram_internal(bus: &MemoryState, addr: u32) -> u8 {
    if let Some(slow_ram) = &bus.slow_ram {
        let offset = (addr - SLOW_RAM_BASE) as usize;
        slow_ram[offset]
    } else {
        OPEN_BUS_BYTE
    }
}

fn read_slow_ram_debug(bus: &MemoryState, addr: u32) -> u8 {
    read_slow_ram_internal(bus, addr)
}

fn read_slow_ram_word_internal(bus: &MemoryState, addr: u32) -> u16 {
    if let Some(slow_ram) = &bus.slow_ram {
        let offset = (addr - SLOW_RAM_BASE) as usize;
        u16::from_be_bytes([slow_ram[offset], slow_ram[offset + 1]])
    } else {
        OPEN_BUS_WORD
    }
}

fn read_slow_ram_word_debug(bus: &MemoryState, addr: u32) -> u16 {
    read_slow_ram_word_internal(bus, addr)
}

fn write_slow_ram_internal(bus: &mut MemoryState, addr: u32, val: u8) {
    if let Some(slow_ram) = &mut bus.slow_ram {
        let offset = (addr - SLOW_RAM_BASE) as usize;
        slow_ram[offset] = val;
    }
}

fn write_slow_ram_debug(bus: &mut MemoryState, addr: u32, val: u8) {
    write_slow_ram_internal(bus, addr, val);
}

fn write_slow_ram_word_internal(bus: &mut MemoryState, addr: u32, val: u16) {
    if let Some(slow_ram) = &mut bus.slow_ram {
        let offset = (addr - SLOW_RAM_BASE) as usize;
        let bytes = val.to_be_bytes();
        slow_ram[offset] = bytes[0];
        slow_ram[offset + 1] = bytes[1];
    }
}

fn write_slow_ram_word_debug(bus: &mut MemoryState, addr: u32, val: u16) {
    write_slow_ram_word_internal(bus, addr, val);
}

fn read_slow_ram(bus: &mut MemoryState, addr: u32) -> BusResult<u8> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        BusResult::Ready(read_slow_ram_internal(bus, addr))
    }
}

fn read_slow_ram_word(bus: &mut MemoryState, addr: u32) -> BusResult<u16> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        BusResult::Ready(read_slow_ram_word_internal(bus, addr))
    }
}

fn write_slow_ram(bus: &mut MemoryState, addr: u32, val: u8) -> BusResult<()> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        write_slow_ram_internal(bus, addr, val);
        BusResult::Ready(())
    }
}

fn write_slow_ram_word(bus: &mut MemoryState, addr: u32, val: u16) -> BusResult<()> {
    if bus.chip_ram_blocked {
        BusResult::WaitState
    } else {
        write_slow_ram_word_internal(bus, addr, val);
        BusResult::Ready(())
    }
}

fn read_kickstart_rom_internal(bus: &MemoryState, addr: u32) -> u8 {
    let mask = crate::memory_state::MASK_KICKSTART_ADDRESS;
    let idx = (addr as usize) & mask;
    bus.kickstart_rom.0[idx]
}

fn read_kickstart_rom_debug(bus: &MemoryState, addr: u32) -> u8 {
    read_kickstart_rom_internal(bus, addr)
}

fn read_kickstart_rom_word_internal(bus: &MemoryState, addr: u32) -> u16 {
    let mask = crate::memory_state::MASK_KICKSTART_ADDRESS;
    let idx = (addr as usize) & mask;
    u16::from_be_bytes([
        bus.kickstart_rom.0[idx],
        bus.kickstart_rom.0[(idx + 1) & mask],
    ])
}

fn read_kickstart_rom_word_debug(bus: &MemoryState, addr: u32) -> u16 {
    read_kickstart_rom_word_internal(bus, addr)
}

fn write_kickstart_rom_internal(bus: &mut MemoryState, addr: u32, val: u8) {
    if addr >= config::address_map::KICKSTART_BASE {
        let mask = crate::memory_state::MASK_KICKSTART_ADDRESS;
        let idx = (addr as usize) & mask;
        bus.kickstart_rom.0[idx] = val;
    }
}

fn write_kickstart_rom_debug(bus: &mut MemoryState, addr: u32, val: u8) {
    write_kickstart_rom_internal(bus, addr, val);
}

fn write_kickstart_rom_word_internal(bus: &mut MemoryState, addr: u32, val: u16) {
    if addr >= config::address_map::KICKSTART_BASE {
        let mask = crate::memory_state::MASK_KICKSTART_ADDRESS;
        let idx = (addr as usize) & mask;
        let bytes = val.to_be_bytes();
        bus.kickstart_rom.0[idx] = bytes[0];
        let next_idx = (idx + 1) & mask;
        bus.kickstart_rom.0[next_idx] = bytes[1];
    }
}

fn write_kickstart_rom_word_debug(bus: &mut MemoryState, addr: u32, val: u16) {
    write_kickstart_rom_word_internal(bus, addr, val);
}

fn read_kickstart_rom(bus: &mut MemoryState, addr: u32) -> BusResult<u8> {
    BusResult::Ready(read_kickstart_rom_internal(bus, addr))
}

fn read_kickstart_rom_word(bus: &mut MemoryState, addr: u32) -> BusResult<u16> {
    BusResult::Ready(read_kickstart_rom_word_internal(bus, addr))
}

fn write_kickstart_rom(_bus: &mut MemoryState, _addr: u32, _val: u8) -> BusResult<()> {
    BusResult::Ready(())
}

fn write_kickstart_rom_word(_bus: &mut MemoryState, _addr: u32, _val: u16) -> BusResult<()> {
    BusResult::Ready(())
}

fn read_open_bus_internal(_bus: &MemoryState, _addr: u32) -> u8 {
    OPEN_BUS_BYTE
}

fn read_open_bus_debug(bus: &MemoryState, addr: u32) -> u8 {
    read_open_bus_internal(bus, addr)
}

fn read_open_bus_word_internal(_bus: &MemoryState, _addr: u32) -> u16 {
    OPEN_BUS_WORD
}

fn read_open_bus_word_debug(bus: &MemoryState, addr: u32) -> u16 {
    read_open_bus_word_internal(bus, addr)
}

fn write_open_bus_internal(_bus: &mut MemoryState, _addr: u32, _val: u8) {}

fn write_open_bus_debug(bus: &mut MemoryState, addr: u32, val: u8) {
    write_open_bus_internal(bus, addr, val);
}

fn write_open_bus_word_internal(_bus: &mut MemoryState, _addr: u32, _val: u16) {}

fn write_open_bus_word_debug(bus: &mut MemoryState, addr: u32, val: u16) {
    write_open_bus_word_internal(bus, addr, val);
}

fn read_open_bus(bus: &mut MemoryState, addr: u32) -> BusResult<u8> {
    BusResult::Ready(read_open_bus_internal(bus, addr))
}

fn read_open_bus_word(bus: &mut MemoryState, addr: u32) -> BusResult<u16> {
    BusResult::Ready(read_open_bus_word_internal(bus, addr))
}

fn write_open_bus(bus: &mut MemoryState, addr: u32, val: u8) -> BusResult<()> {
    write_open_bus_internal(bus, addr, val);
    BusResult::Ready(())
}

fn write_open_bus_word(bus: &mut MemoryState, addr: u32, val: u16) -> BusResult<()> {
    write_open_bus_word_internal(bus, addr, val);
    BusResult::Ready(())
}

pub const CHIP_RAM_HANDLER: StorageBank = StorageBank {
    bank: BankKind::ChipRam,
    read_byte: read_chip_ram,
    write_byte: write_chip_ram,
    read_word: read_chip_ram_word,
    write_word: write_chip_ram_word,
    read_byte_debug: MemoryState::read_chip_byte_debug,
    write_byte_debug: MemoryState::write_chip_byte_debug,
    read_word_debug: MemoryState::read_chip_word_debug,
    write_word_debug: MemoryState::write_chip_word_debug,
};

pub const FAST_RAM_HANDLER: StorageBank = StorageBank {
    bank: BankKind::FastRam,
    read_byte: read_fast_ram,
    write_byte: write_fast_ram,
    read_word: read_fast_ram_word,
    write_word: write_fast_ram_word,
    read_byte_debug: read_fast_ram_debug,
    write_byte_debug: write_fast_ram_debug,
    read_word_debug: read_fast_ram_word_debug,
    write_word_debug: write_fast_ram_word_debug,
};

pub const CIA_HANDLER: StorageBank = StorageBank {
    bank: BankKind::Cia,
    read_byte: read_open_bus,
    write_byte: write_open_bus,
    read_word: read_open_bus_word,
    write_word: write_open_bus_word,
    read_byte_debug: read_open_bus_debug,
    write_byte_debug: write_open_bus_debug,
    read_word_debug: read_open_bus_word_debug,
    write_word_debug: write_open_bus_word_debug,
};

pub const SLOW_RAM_HANDLER: StorageBank = StorageBank {
    bank: BankKind::SlowRam,
    read_byte: read_slow_ram,
    write_byte: write_slow_ram,
    read_word: read_slow_ram_word,
    write_word: write_slow_ram_word,
    read_byte_debug: read_slow_ram_debug,
    write_byte_debug: write_slow_ram_debug,
    read_word_debug: read_slow_ram_word_debug,
    write_word_debug: write_slow_ram_word_debug,
};

pub const RTC_HANDLER: StorageBank = StorageBank {
    bank: BankKind::Rtc,
    read_byte: read_open_bus,
    write_byte: write_open_bus,
    read_word: read_open_bus_word,
    write_word: write_open_bus_word,
    read_byte_debug: read_open_bus_debug,
    write_byte_debug: write_open_bus_debug,
    read_word_debug: read_open_bus_word_debug,
    write_word_debug: write_open_bus_word_debug,
};

pub const CUSTOM_CHIPS_HANDLER: StorageBank = StorageBank {
    bank: BankKind::CustomChips,
    read_byte: read_open_bus,
    write_byte: write_open_bus,
    read_word: read_open_bus_word,
    write_word: write_open_bus_word,
    read_byte_debug: read_open_bus_debug,
    write_byte_debug: write_open_bus_debug,
    read_word_debug: read_open_bus_word_debug,
    write_word_debug: write_open_bus_word_debug,
};

pub const KICKSTART_ROM_HANDLER: StorageBank = StorageBank {
    bank: BankKind::KickstartRom,
    read_byte: read_kickstart_rom,
    write_byte: write_kickstart_rom,
    read_word: read_kickstart_rom_word,
    write_word: write_kickstart_rom_word,
    read_byte_debug: read_kickstart_rom_debug,
    write_byte_debug: write_kickstart_rom_debug,
    read_word_debug: read_kickstart_rom_word_debug,
    write_word_debug: write_kickstart_rom_word_debug,
};

pub const OPEN_BUS_HANDLER: StorageBank = StorageBank {
    bank: BankKind::OpenBus,
    read_byte: read_open_bus,
    write_byte: write_open_bus,
    read_word: read_open_bus_word,
    write_word: write_open_bus_word,
    read_byte_debug: read_open_bus_debug,
    write_byte_debug: write_open_bus_debug,
    read_word_debug: read_open_bus_word_debug,
    write_word_debug: write_open_bus_word_debug,
};
