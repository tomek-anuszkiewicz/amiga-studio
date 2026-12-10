//! Extended ADF fixture bytes shared by codec and mount tests.

#![allow(dead_code)]

use floppy_image::FORMATTED_DISK_BYTES;

pub type Entry = (u8, u32, Vec<u8>);

pub fn image(entries: &[Entry]) -> Vec<u8> {
    let mut bytes = b"UAE-1ADF".to_vec();
    bytes.extend(0x4567_u16.to_be_bytes());
    bytes.extend((entries.len() as u16).to_be_bytes());
    for (index, (kind, count, bytes_on_disk)) in entries.iter().enumerate() {
        bytes.extend((0x8000 | index as u16).to_be_bytes());
        bytes.extend([0, *kind]);
        bytes.extend((bytes_on_disk.len() as u32).to_be_bytes());
        bytes.extend(count.to_be_bytes());
    }
    for (_, _, data) in entries {
        bytes.extend(data);
    }
    bytes
}

pub fn malformed_images(valid: &[u8]) -> Vec<(Vec<u8>, &'static str)> {
    let mut malformed = vec![
        (vec![0; 12], "Unsupported ADF length"),
        (b"UAE-1ADF".to_vec(), "header"),
        (valid[..20].to_vec(), "descriptor table"),
        (valid[..25].to_vec(), "truncated track allocation"),
        (image(&[(1, 17, vec![0; 2])]), "used bit count"),
        (image(&[(0, 0, vec![0; 4])]), "eleven"),
        (image(&[(1, 8, vec![0; 3])]), "odd track allocation"),
        (image(&[(2, 8, vec![0; 2])]), "unsupported track type"),
        (image(&[(1, 190_000, vec![0; 24_000])]), "density"),
    ];
    let mut multiple_revolutions = valid.to_vec();
    multiple_revolutions[14] = 1;
    malformed.push((multiple_revolutions, "multiple revolutions"));
    let mut padded = valid.to_vec();
    padded.resize(FORMATTED_DISK_BYTES, 0);
    malformed.push((padded, "Unexpected data"));
    malformed
}
