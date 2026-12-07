use save_state::disk_image::mfm::{decode_amiga_sector, encode_amiga_sector, MfmError};

#[test]
fn independent_zero_sector_decodes_and_rejects_corrupt_checksums() {
    // Literal AmigaDOS sector: zero payload, FF00000B header, masked header XOR 4.
    // This fixture never calls the encoder being checked.
    let mut raw = vec![0xaa; 1088];
    raw[4..16].copy_from_slice(&[
        0x44, 0x89, 0x44, 0x89, 0x55, 0x2a, 0xaa, 0xa5, 0x55, 0x2a, 0xaa, 0xa9,
    ]);
    raw[16] = 0x2a;
    raw[55] = 0xa4;
    assert_eq!(decode_amiga_sector(&raw), Ok((0, 0, [0; 512])));
    let mut header = raw.clone();
    header[11] ^= 1;
    assert_eq!(
        decode_amiga_sector(&header),
        Err(MfmError::HeaderChecksumMismatch)
    );
    let mut data = raw.clone();
    data[64] ^= 1;
    assert_eq!(
        decode_amiga_sector(&data),
        Err(MfmError::DataChecksumMismatch)
    );
    let mut invalid = raw.clone();
    invalid[8] ^= 0x40;
    assert_eq!(decode_amiga_sector(&invalid), Err(MfmError::InvalidFormat));
    assert_eq!(
        decode_amiga_sector(&raw[..100]),
        Err(MfmError::BufferTooShort)
    );
    // The leading preamble moves sync to byte four: a nearly complete body is short too.
    assert_eq!(
        decode_amiga_sector(&raw[..1087]),
        Err(MfmError::BufferTooShort)
    );
    raw[4..8].fill(0xaa);
    assert_eq!(decode_amiga_sector(&raw), Err(MfmError::SyncNotFound));
}

#[test]
fn sector_has_preamble_and_independent_masked_checksums() {
    let mut data = [0u8; 512];
    data[..4].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    let sector = encode_amiga_sector(0, 0, &data);
    assert_eq!(sector.len(), 1088);
    assert_eq!(
        &sector[..8],
        &[0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89, 0x44, 0x89]
    );
    // FF00000B odd/even data positions, independent of inserted clock bits.
    let longs: Vec<u32> = sector
        .chunks_exact(4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()) & 0x5555_5555)
        .collect();
    assert_eq!(longs[2], 0x5500_0005);
    assert_eq!(longs[3], 0x5500_0001);
    // Stored checksums contain the XOR of encoded data positions, never clock bits.
    assert_eq!((longs[12] << 1) | longs[13], 0x0000_0004);
    assert_eq!((longs[14] << 1) | longs[15], 0x1104_5544);
}
