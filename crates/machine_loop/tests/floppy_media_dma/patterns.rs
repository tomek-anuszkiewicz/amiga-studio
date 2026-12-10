//! Raw DD track patterns shared by the machine DMA and ADF codec tests.

#![allow(dead_code)]

const ZERO_SURFACE_0: &[u8; 12_500] =
    include_bytes!("../../../floppy/tests/fixtures/zero_sector_surface_0.bin");

pub fn zero_track(surface: u8) -> [u8; 12_500] {
    let mut raw = *ZERO_SURFACE_0;
    for sector in raw[..11 * 1088].chunks_exact_mut(1088) {
        // Update only the surface byte and the corresponding header checksum.
        let odd = (surface >> 1) & 0x55;
        let even = surface & 0x55;
        sector[9] = odd;
        sector[13] = even;
        sector[53] = odd ^ even;
        add_clocks(&mut sector[8..56], true);
    }
    raw
}

pub fn marked_track(surface: u8) -> [u8; 12_500] {
    let mut raw = zero_track(surface);
    // Sector zero repeats the surface byte 512 times. The 128 equal longwords
    // in each half cancel in the payload checksum.
    raw[64..576].fill((surface >> 1) & 0x55);
    raw[576..1088].fill(surface & 0x55);
    add_clocks(&mut raw[64..1089], false);
    raw
}

fn add_clocks(bytes: &mut [u8], mut previous: bool) {
    for byte in bytes {
        let mut clocked = *byte & 0x55;
        for data_bit in (0..8).step_by(2).rev() {
            let current = clocked & (1 << data_bit) != 0;
            if !previous && !current {
                clocked |= 1 << (data_bit + 1);
            }
            previous = current;
        }
        *byte = clocked;
    }
}

fn labeled_sector(number: usize, odd: u8, even: u8) -> [u8; 1088] {
    let start = number * 1088;
    let mut raw = [0xaa; 1088];
    raw[..64].copy_from_slice(&ZERO_SURFACE_0[start..start + 64]);
    // The label's first odd longword gains one data bit. Its checksum does too.
    raw[19..21].copy_from_slice(&[0xa9, 0x2a]);
    raw[55..57].copy_from_slice(if number == 0 {
        &[0xa5, 0x2a]
    } else {
        &[0x24, 0xaa]
    });
    raw[64..576].fill(odd);
    raw[576..].fill(even);
    raw
}

pub fn labeled_write_with_mixed_tail() -> [u8; 1088] {
    // MFM for a payload of $a5 ending in $16 $f3, with its stored data checksum.
    let mut raw = labeled_sector(0, 0x52, 0x25);
    raw[62..64].copy_from_slice(&[0x4a, 0x55]);
    raw[574..576].copy_from_slice(&[0xa9, 0x51]);
    raw[1086..].copy_from_slice(&[0x14, 0x51]);
    raw
}

pub fn circular_writes() -> [[u8; 1088]; 4] {
    let mut corrupt = labeled_sector(0, 0x11, 0x51); // Payload $73 before corruption.
    corrupt[64] = 0x91; // First clock after the zero data checksum.
    corrupt[63] ^= 1;
    [
        labeled_sector(0, 0xa4, 0x51), // Payload $59.
        labeled_sector(0, 0xaa, 0xaa), // Only the label changes.
        corrupt,
        labeled_sector(1, 0x4a, 0xa4), // Payload $84 claims the following sector's number.
    ]
}

pub fn trailing_gap_write() -> Vec<u8> {
    let mut raw = vec![0x92; 3 * 1088];
    raw.extend(labeled_sector(0, 0x49, 0x11)); // Payload $93.
    raw.extend_from_slice(&[0x92; 512]);
    raw
}
