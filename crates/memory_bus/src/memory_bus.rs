//! Motherboard MemoryBus Router & Subsystem Dispatch
//!
//! Provides zero-cost stack-allocated 24-bit physical address routing across
//! physical storage (`PhysicalMemory`), custom chips (`Agnus`, `Denise`, `Paula`),
//! peripheral controllers (`CIA-A`, `CIA-B`), and expansion hardware (`RTC`).

use agnus::Agnus;
use cia::Cia;
use config::cpu_bus::{BusResult, CpuBus};
use denise::Denise;
use paula::Paula;
use physical_memory::{PhysicalMemory, MASK_PHYSICAL_ADDRESS};
use rtc::RtcMsm6242b;

pub use physical_memory;

mod banks;
mod cia_registers;
mod custom_registers;

pub use banks::{build_cpu_bank_map, CpuBankMap};

/// Zero-cost stack-allocated router implementing `CpuBus` across all subsystems
#[derive(Debug)]
pub struct MemoryBus<'a> {
    pub mem: &'a mut PhysicalMemory,
    pub banks: &'a mut CpuBankMap,
    pub agnus: &'a mut Agnus,
    pub denise: &'a mut Denise,
    pub paula: &'a mut Paula,
    pub cia_a: &'a mut Cia,
    pub cia_b: &'a mut Cia,
    pub rtc: &'a mut RtcMsm6242b,
}

impl<'a> MemoryBus<'a> {
    /// Physical memory map constants decoded by Gary logic
    pub const BANK_RTC: u8 = 0xDC;

    pub const RTC_START: u32 = 0xDC0000;
    pub const RTC_END: u32 = 0xDC003F;

    const BIT_CIAA_PA_OVL: u8 = 0x01;
}

impl CpuBus for MemoryBus<'_> {
    fn read_byte(&mut self, address: u32) -> BusResult<u8> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let (result, shared_wait) = (self.banks[(address >> 16) as usize].read_byte)(self, address);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn read_word(&mut self, address: u32) -> BusResult<u16> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let (result, shared_wait) = (self.banks[(address >> 16) as usize].read_word)(self, address);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let (result, shared_wait) =
            (self.banks[(address >> 16) as usize].write_byte)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_tas_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let (result, shared_wait) =
            (self.banks[(address >> 16) as usize].write_tas_byte)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_word(&mut self, address: u32, value: u16) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let (result, shared_wait) =
            (self.banks[(address >> 16) as usize].write_word)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn read_word_untimed(&self, address: u32) -> u16 {
        self.read_word_debug(address)
    }
}

impl MemoryBus<'_> {
    /// Inspects the live board without advancing time or applying read effects.
    pub fn read_word_debug(&self, address: u32) -> u16 {
        let address = address & MASK_PHYSICAL_ADDRESS;
        (self.banks[(address >> 16) as usize].read_word_debug)(self, address)
    }
}
