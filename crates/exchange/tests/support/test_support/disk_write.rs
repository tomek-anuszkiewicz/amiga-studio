//! Build a guest DMA program that records a known sector at the next index.

/// AmigaDOS sector zero of track zero, including an optional label.
fn sector_at_index(surface: u8, data: &[u8; 512], label: u32) -> Vec<u8> {
    const MASK: u32 = 0x5555_5555;
    fn pair(word: u32) -> [u32; 2] {
        [(word >> 1) & MASK, word & MASK]
    }
    let mut header = Vec::new();
    let info = u32::from_be_bytes([0xff, surface, 0, 11]);
    for word in [info, label, 0, 0, 0] {
        header.extend(pair(word));
    }
    let (words, _) = data.as_chunks::<4>();
    let data_words = words.iter().copied().map(u32::from_be_bytes);
    let odd = data_words.clone().map(|word| pair(word)[0]);
    let even = data_words.map(|word| pair(word)[1]);
    let payload: Vec<_> = odd.chain(even).collect();
    let checksum = |words: &[u32]| {
        words
            .iter()
            .copied()
            .fold(0, |checksum, word| checksum ^ word)
    };
    let header_check = pair(checksum(&header));
    let payload_check = pair(checksum(&payload));
    let mut bytes = vec![0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89, 0x44, 0x89];
    let mut previous = 0x89u8;
    for data in header
        .into_iter()
        .chain(header_check)
        .chain(payload_check)
        .chain(payload)
        .flat_map(u32::to_be_bytes)
    {
        let encoded = data | (!(data << 1 | data >> 1 | previous << 7) & 0xaa);
        bytes.push(encoded);
        previous = encoded;
    }
    bytes
}

pub fn indexed_sector_write(
    surface: u8,
    data: &[u8; 512],
    trailing_bytes: usize,
) -> (Vec<u8>, Vec<u8>) {
    use config::custom_reg::{agnus, paula};
    let mut sector = sector_at_index(surface, data, 0x1234_5678);
    sector.resize(sector.len() + trailing_bytes, 0xaa);
    let length = 0xc000 | sector.len() as u16 / 2;
    let head_select = 0x77 & !(surface << 2);
    let mut program = vec![
        0x13,
        0xfc,
        0,
        head_select,
        0x00,
        0xbf,
        0xd1,
        0x00, // Select DF0 and its requested head.
        0x08,
        0x39,
        0x00,
        0x05,
        0x00,
        0xbf,
        0xe0,
        0x01, // Test active-low READY.
        0x66,
        0xf6, // Wait for spin-up.
        0x10,
        0x39,
        0x00,
        0xbf,
        0xdd,
        0x00, // Clear an earlier CIA-B INDEX interrupt.
        0x08,
        0x39,
        0x00,
        0x04,
        0x00,
        0xbf,
        0xdd,
        0x00, // Test pending INDEX.
        0x67,
        0xf6, // Wait for a new index pulse.
    ];
    for (register, value) in [
        (paula::REGISTER_DSKLEN, 0),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, 0x2000),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_DSKLEN, length),
        (paula::REGISTER_DSKLEN, length),
    ] {
        program.extend([0x33, 0xfc]);
        program.extend(value.to_be_bytes());
        program.extend((0xdff000 + u32::from(register)).to_be_bytes());
    }
    program.extend([0x60, 0xfe]);
    (sector, program)
}
