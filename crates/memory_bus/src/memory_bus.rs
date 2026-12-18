//! Owned motherboard memory, bank routing, and custom chips.

use agnus::Agnus;
use banks::MemoryBanks;
use cia::Cia;
use config::address_map::BANK_INDEX_SHIFT;
use denise::Denise;
use paula::Paula;

mod banks;
mod chip_access;
mod cia_registers;
mod cpu_bus;
mod custom_registers;
#[cfg(feature = "test-fault-injection")]
#[path = "../test_support/machine_bus_fault.rs"]
mod machine_bus_fault;
mod memory_state;
mod presets;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/private_dispatch.rs"]
mod private_dispatch;
mod storage_banks;
#[cfg(feature = "cpu-test-support")]
#[path = "../test_support/mod.rs"]
pub mod test_support;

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
pub use rtc;
pub use rtc::RtcMsm6242b;
pub use storage_banks::BankKind;

/// Owns the motherboard devices, address routing and shared memory.
#[derive(Debug, Clone)]
pub struct MachineBus {
    memory: MemoryState,
    banks: MemoryBanks,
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

    /// Borrows the CPU port for the backing storage map, including its device placeholders.
    pub fn storage_cpu_bus(&mut self) -> CpuBus<'_> {
        self.memory.cpu_bus()
    }

    /// Lends the Chip RAM bytes to DMA without CPU address decoding.
    pub fn chip_ram_for_dma(&mut self) -> ChipRamBus<'_> {
        self.memory.chip_ram_for_dma()
    }

    /// Borrows the participants in Agnus DMA and delivery of a granted Paula disk word.
    pub fn dma_parts(&mut self) -> (&mut Agnus, &mut Paula, ChipRamBus<'_>) {
        (
            &mut self.agnus,
            &mut self.paula,
            self.memory.chip_ram_for_dma(),
        )
    }

    /// Records the Chip RAM contention state for the next CPU access.
    pub fn set_chip_ram_blocked(&mut self, blocked: bool) {
        self.memory.chip_ram_blocked = blocked;
    }

    /// Reports the contention state used by the CPU and storage maps.
    pub fn is_chip_ram_blocked(&self) -> bool {
        self.memory.is_chip_ram_blocked()
    }

    /// Reports whether the low banks currently select Kickstart ROM.
    pub fn is_low_memory_overlay_active(&self) -> bool {
        self.memory.is_low_memory_overlay_active()
    }

    /// Clears RAM and resets the overlay in both the storage and CPU maps.
    pub fn reset_memory(&mut self) {
        self.memory.reset();
        self.set_boot_overlay(true);
    }

    /// Resets memory contention and the overlay while preserving RAM.
    pub fn reset_memory_warm(&mut self) {
        self.memory.reset_warm();
        self.set_boot_overlay(true);
    }

    /// Copies the memory data for save states and detached inspection.
    pub fn memory_snapshot(&self) -> MemoryState {
        self.memory.clone()
    }

    /// Reports which device or storage region the live CPU map selects for a bank.
    pub fn bank_kind(&self, bank: usize) -> BankKind {
        self.banks[bank].kind
    }

    /// Borrows the installed Kickstart ROM bytes.
    pub fn kickstart_rom(&self) -> &[u8] {
        self.memory.kickstart_rom()
    }

    /// Borrows the Chip, Slow and Fast RAM buffers and the Kickstart ROM.
    pub fn storage(&self) -> (&[u8], Option<&[u8]>, Option<&[u8]>, &[u8]) {
        let (chip, slow, fast, rom) = self.memory.storage();
        (chip, slow.as_deref(), fast.as_deref(), rom.as_slice())
    }

    /// Reads the backing storage map without querying live devices.
    pub fn read_storage_byte_debug(&self, address: u32) -> u8 {
        self.memory.read_byte_debug(address)
    }

    /// Reads the backing storage map without querying live devices.
    pub fn read_storage_word_debug(&self, address: u32) -> u16 {
        self.memory.read_word_debug(address)
    }

    /// Edits backing storage without invoking live devices or arbitration.
    pub fn write_storage_byte_debug(&mut self, address: u32, value: u8) {
        self.memory.write_byte_debug(address, value);
    }

    /// Edits a backing storage word without invoking live devices or arbitration.
    pub fn write_word_debug(&mut self, address: u32, value: u16) {
        self.memory.write_word_debug(address, value);
    }

    /// Loads bytes into the backing storage map, with size validation for ROM images.
    pub fn write_storage_bytes_debug(
        &mut self,
        address: u32,
        data: &[u8],
    ) -> Result<usize, KickstartSizeError> {
        self.memory.write_bytes_debug(address, data)
    }

    /// Reads physical Chip RAM without applying the CPU overlay or arbitration.
    pub fn read_chip_word_debug(&self, address: u32) -> u16 {
        self.memory.read_chip_word_debug(address)
    }

    /// Reads physical Chip RAM without applying the CPU overlay or arbitration.
    pub fn read_chip_byte_debug(&self, address: u32) -> u8 {
        self.memory.read_chip_byte_debug(address)
    }

    /// Seeds physical Chip RAM without applying the CPU overlay or consuming a DMA grant.
    pub fn write_chip_word_debug(&mut self, address: u32, value: u16) {
        self.memory.write_chip_word_debug(address, value);
    }

    /// Seeds physical Chip RAM without applying the CPU overlay or consuming a DMA grant.
    pub fn write_chip_byte_debug(&mut self, address: u32, value: u8) {
        self.memory.write_chip_byte_debug(address, value);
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
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        (self.banks[bank].read_word_debug)(self, address)
    }
}
