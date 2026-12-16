#![allow(dead_code)]

use config::chip_ram::{ChipRamAccess, MASK_OCS_DMA_ADDRESS};

/// Chip RAM storage for standalone Agnus tests and benchmarks.
#[derive(Debug, Clone, PartialEq)]
pub struct TestChipRam {
    bytes: Vec<u8>,
}

impl Default for TestChipRam {
    fn default() -> Self {
        Self::from(vec![0; 512 * 1024])
    }
}

impl From<Vec<u8>> for TestChipRam {
    fn from(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
}

impl TestChipRam {
    pub fn reset_from(&mut self, initial: &Self) {
        self.bytes.copy_from_slice(&initial.bytes);
    }
}

impl std::ops::Deref for TestChipRam {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}
impl std::ops::DerefMut for TestChipRam {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

impl ChipRamAccess for TestChipRam {
    fn read_chip_word(&mut self, address: u32) -> u16 {
        let address = address & MASK_OCS_DMA_ADDRESS;
        let offset = address as usize & (self.bytes.len() - 1);
        u16::from_be_bytes([self.bytes[offset], self.bytes[offset + 1]])
    }
    fn write_chip_word(&mut self, address: u32, value: u16) {
        let address = address & MASK_OCS_DMA_ADDRESS;
        let offset = address as usize & (self.bytes.len() - 1);
        self.bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
    }
}
