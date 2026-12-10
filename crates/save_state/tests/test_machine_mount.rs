//! Rejected disk images leave the currently mounted source and machine intact.

#[path = "../../floppy_image/tests/support/extended_adf.rs"]
mod extended_adf;

use extended_adf::{image, malformed_images};
use floppy_image::FORMATTED_DISK_BYTES;
use machine_loop::A500Machine;
use save_state::{machine::mount_with_name, MediaSources};

#[test]
fn an_old_signature_cannot_mount_as_an_ordinary_disk() {
    let mut padded = vec![0; FORMATTED_DISK_BYTES];
    padded[..8].copy_from_slice(b"UAE--ADF");
    let mut machine = A500Machine::new(config::A500Config::default());
    let mut sources = MediaSources::default();
    assert!(mount_with_name(
        &mut machine,
        &mut sources,
        0,
        Some(&padded),
        Some("old.adf")
    )
    .is_err());
    assert!(!machine.floppy.drive(0).disk_inserted);

    let valid = image(&[(1, 8, vec![0x18, 0x71])]);
    mount_with_name(
        &mut machine,
        &mut sources,
        0,
        Some(&valid),
        Some("valid.adf"),
    )
    .unwrap();
    let original = machine.save_state();
    for (bad, reason) in malformed_images(&valid) {
        let failure = mount_with_name(&mut machine, &mut sources, 0, Some(&bad), Some("bad.adf"));
        assert!(failure.unwrap_err().contains(reason), "{reason}");
        assert_eq!(machine.save_state(), original);
        let source = sources.disks[0].as_ref().unwrap();
        assert_eq!(source.name.as_deref(), Some("valid.adf"));
        assert_eq!(source.bytes, valid);
    }
}

#[test]
fn mounting_checks_descriptors_beyond_the_drives_surfaces() {
    let mut entries = vec![(1, 0, vec![0x2a, 0xc5]); 166];
    entries[0] = (0, 0, vec![0x22; 11 * 512]);
    entries[1] = (1, 21, vec![0x4b, 0x35, 0xd6, 0xa4]);
    entries[2] = (0, 45_056, vec![0x86; 11 * 512]);
    entries[164] = (1, 16, vec![0xa5, 0xc3]);
    let original = image(&entries);
    let mut bad = original.clone();
    bad[12 + 165 * 12 + 3] = 2;
    let mut machine = A500Machine::new(config::A500Config::default());
    let mut sources = MediaSources::default();
    mount_with_name(
        &mut machine,
        &mut sources,
        0,
        Some(&original),
        Some("current.adf"),
    )
    .unwrap();
    let mounted = machine.save_state();
    let rejected = mount_with_name(&mut machine, &mut sources, 0, Some(&bad), Some("bad.adf"));
    assert!(rejected.unwrap_err().contains("unsupported track type"));
    assert_eq!(machine.save_state(), mounted);
    let source = sources.disks[0].as_ref().unwrap();
    assert_eq!(source.name.as_deref(), Some("current.adf"));
    assert_eq!(source.bytes, original);
}
