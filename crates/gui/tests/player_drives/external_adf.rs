use super::{
    execute, file_mount, guest_read_sector_zero, owner_with_latched_motors_for, read_only,
    write_drive_at_index, ADF_BYTES,
};
use std::fs;

#[test]
fn guest_writes_only_sector_zero_of_the_selected_external_adf_before_ejection() {
    let directory = tempfile::tempdir().unwrap();
    let fills = [0x11, 0x22, 0x33, 0x44];
    let mut expected = fills.map(|fill| vec![fill; ADF_BYTES]);
    let paths = fills.map(|fill| directory.path().join(format!("disk-{fill:02x}.adf")));
    let mut owner = owner_with_latched_motors_for([true; 4]);
    for (drive, path) in paths.iter().enumerate() {
        fs::write(path, &expected[drive]).unwrap();
        execute(
            &mut owner,
            file_mount(drive, &format!("disk-{drive}"), path),
        );
        execute(&mut owner, read_only(drive, false));
    }
    assert!(owner
        .status()
        .drives
        .iter()
        .all(|drive| drive.connected && drive.inserted && drive.write_access && !drive.read_only));

    // DF0 already has a writable sector test and stays mounted as another write target.
    for drive in 1..paths.len() {
        assert_eq!(
            guest_read_sector_zero(&mut owner, drive),
            [u32::from_be_bytes([fills[drive]; 4]); 128],
            "DF{drive} DMA read of sector zero"
        );
        let mut payload = [0xa0 + drive as u8; 512];
        payload[510..].copy_from_slice(&[0x3e, 0x7d]);
        write_drive_at_index(&mut owner, drive, &payload);
        expected[drive][..payload.len()].copy_from_slice(&payload);

        for (mounted, (path, expected)) in paths.iter().zip(&expected).enumerate() {
            let actual = fs::read(path).unwrap();
            assert_eq!(actual.len(), expected.len(), "DF{mounted} ADF length");
            if let Some((offset, (actual, expected))) = actual
                .iter()
                .zip(expected)
                .enumerate()
                .find(|(_, (actual, expected))| actual != expected)
            {
                panic!(
                    "After writing DF{drive}, DF{mounted} byte {offset:#x} was {actual:#04x}, expected {expected:#04x}"
                );
            }
        }
    }
}
