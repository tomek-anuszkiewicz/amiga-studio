use config::VideoStandard;
use machine_loop::A500Machine;

use super::fixture::start_dma;
use super::sector_disk::{self, DISK_PAYLOAD_BYTES};

pub fn mounted(standard: VideoStandard, side: u8, adf: &[u8]) -> A500Machine {
    super::fixture::mounted(standard, side, sector_disk::disk(standard, adf))
}

pub fn reading(standard: VideoStandard, side: u8, words: u16) -> A500Machine {
    let mut machine = mounted(standard, side, &vec![0; DISK_PAYLOAD_BYTES]);
    // Keep an earlier word queued at the end of the header and wrap reads.
    machine.memory_bus.agnus.hpos = 120;
    start_dma(&mut machine, 0x2000, 0x8000 | words, 0x4489);
    machine
}

// Give the sector a nonzero label and independently repair its header checksum.
pub fn labeled_sector(number: u8, data: &[u8; 512]) -> Vec<u8> {
    sector_disk::sector(0, usize::from(number), data, true).to_vec()
}
