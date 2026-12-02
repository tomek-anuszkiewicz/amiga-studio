use config::VideoStandard;
use machine_loop::A500Machine;
use save_state::disk_image::{mfm::encode_amiga_sector, prepare_adf, FORMATTED_DISK_BYTES};

use super::fixture::start_dma;

pub fn mounted(standard: VideoStandard, side: u8, adf: &[u8]) -> A500Machine {
    super::fixture::mounted(standard, side, prepare_adf(adf).unwrap())
}

pub fn reading(standard: VideoStandard, side: u8, words: u16) -> A500Machine {
    let mut machine = mounted(standard, side, &vec![0; FORMATTED_DISK_BYTES]);
    // Keep an earlier word queued at the end of the header and wrap reads.
    machine.agnus.hpos = 120;
    start_dma(&mut machine, 0x2000, 0x8000 | words, 0x4489);
    machine
}

// Give the sector a nonzero label and independently repair its header checksum.
pub fn labeled_sector(number: u8, data: &[u8; 512]) -> Vec<u8> {
    let mut raw = encode_amiga_sector(0, number, data);
    raw[19] ^= 1;
    raw[55] ^= 1;
    let mut previous = raw[7];
    for byte in &mut raw[8..] {
        let data = *byte & 0x55;
        *byte = data | (!(data << 1 | data >> 1 | previous << 7) & 0xaa);
        previous = *byte;
    }
    raw
}
