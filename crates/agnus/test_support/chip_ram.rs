#![allow(dead_code)]

use config::chip_ram::ChipRamBus;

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
    pub fn port(&mut self) -> ChipRamBus<'_> {
        let mut port = ChipRamBus::mirrored(&mut self.bytes);
        port.report_dma_grant(true);
        port
    }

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
