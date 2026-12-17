//! Owned motherboard memory, bank routing, and custom chips.

use agnus::Agnus;
use cia::Cia;
use denise::Denise;
use paula::Paula;

mod banks;
mod chip_access;
mod cia_registers;
mod cpu_bus;
mod custom_registers;
mod memory_state;
mod presets;
mod storage_banks;
#[cfg(feature = "cpu-test-support")]
#[path = "../test_support/mod.rs"]
pub mod test_support;

pub use banks::{MemoryBank, MemoryBanks};
pub use config::chip_ram::ChipRamBus;
pub use config::cpu_bus::{MASK_PHYSICAL_ADDRESS, MASK_WORD_ADDRESS};
pub use config::{
    A500Config, A500Preset, ChipRamSize, FastRamSize, RtcModel, SlowRamSize, VideoStandard,
    OPEN_BUS_BYTE, OPEN_BUS_WORD,
};
pub use cpu_bus::{BusResult, CpuBus};
pub use memory_state::{
    validate_kickstart_size, KickstartBytes, KickstartSizeError, MemoryState, CHIP_RAM_SIZE_512K,
    DEFAULT_BOOT_SSP, KICKSTART_ROM_SIZE, MAX_FAST_RAM_SIZE, SLOW_RAM_SIZE,
};
pub use presets::{
    build_bank_map, build_preset_bank_map, get_preset_bank_map, BANK_MAP_BARE, BANK_MAP_EXPANDED,
    BANK_MAP_STANDARD,
};
pub use rtc;
pub use rtc::RtcMsm6242b;
pub use storage_banks::{BankKind, StorageBank};

/// Owns the motherboard devices, address routing and shared memory.
#[derive(Debug, Clone)]
pub struct MachineBus {
    pub memory: MemoryState,
    pub banks: MemoryBanks,
    pub agnus: Agnus,
    pub denise: Denise,
    pub paula: Paula,
    pub cia_a: Cia,
    pub cia_b: Cia,
    pub rtc: RtcMsm6242b,
}

impl MachineBus {
    pub fn new(config: A500Config) -> Self {
        Self::from_memory(MemoryState::from_config(config))
    }

    /// Starts the devices for the supplied memory configuration.
    pub fn from_memory(memory: MemoryState) -> Self {
        let config = &memory.config;
        let mut denise = Denise::new(config.denise_model());
        denise
            .frame_builder
            .set_video_standard(config.video_standard());
        Self {
            banks: banks::build_memory_banks(&memory),
            agnus: Agnus::new(config.agnus_model()),
            denise,
            paula: Paula::new(config.video_standard()),
            cia_a: Cia::new(),
            cia_b: Cia::new(),
            rtc: RtcMsm6242b::new(config.rtc()),
            memory,
        }
    }

    /// Installs restored memory and rebuilds the live address table.
    pub fn restore_memory(&mut self, memory: MemoryState) {
        self.banks = banks::build_memory_banks(&memory);
        self.memory = memory;
    }

    /// Borrows the CPU-facing port for the live board.
    pub fn cpu_bus(&mut self) -> CpuBus<'_> {
        CpuBus::machine(self)
    }

    /// Lends the Chip RAM bytes to DMA without CPU address decoding.
    pub fn chip_ram_for_dma(&mut self) -> ChipRamBus<'_> {
        self.memory.chip_ram_for_dma()
    }

    /// Physical memory map constants decoded by Gary logic
    pub const BANK_RTC: u8 = 0xDC;

    pub const RTC_START: u32 = 0xDC0000;
    pub const RTC_END: u32 = 0xDC003F;

    const BIT_CIAA_PA_OVL: u8 = 0x01;
}

impl MachineBus {
    /// Inspects the live board without advancing time or applying read effects.
    pub fn read_word_debug(&self, address: u32) -> u16 {
        let address = address & MASK_PHYSICAL_ADDRESS;
        (self.banks[(address >> 16) as usize].read_word_debug)(self, address)
    }
}
