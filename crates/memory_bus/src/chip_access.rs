//! Runtime transfers and explicit side-effect-free physical inspection.

use crate::MemoryState;
use config::chip_ram::{ChipRamBus, MASK_OCS_DMA_ADDRESS};

impl MemoryState {
    pub fn chip_ram_len(&self) -> usize {
        self.chip_ram.len()
    }

    pub fn read_chip_byte_debug(&self, address: u32) -> u8 {
        self.chip_ram[address as usize & (self.chip_ram_len() - 1)]
    }

    pub fn write_chip_byte_debug(&mut self, address: u32, value: u8) {
        let offset = address as usize & (self.chip_ram_len() - 1);
        self.chip_ram[offset] = value;
    }

    pub fn read_chip_word_debug(&self, address: u32) -> u16 {
        read_word(&self.chip_ram, address)
    }

    pub fn write_chip_word_debug(&mut self, address: u32, value: u16) {
        write_word(&mut self.chip_ram, address, value);
    }

    /// Lends the Chip RAM allocation for DMA without lending the CPU map.
    pub fn chip_ram_for_dma(&mut self) -> ChipRamBus<'_> {
        ChipRamBus::new(&mut self.chip_ram)
    }
}

fn read_word(bytes: &[u8], address: u32) -> u16 {
    let offset = (address & MASK_OCS_DMA_ADDRESS) as usize;
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn write_word(bytes: &mut [u8], address: u32, value: u16) {
    let offset = (address & MASK_OCS_DMA_ADDRESS) as usize;
    bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}
