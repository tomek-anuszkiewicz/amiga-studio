//! Ordinary ADF recordings and prepared media through the drive controller.

#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/packed_disk.rs"]
mod packed_disk;
#[path = "../../machine_loop/tests/floppy_media_dma/patterns.rs"]
mod patterns;

use common::{capture, spin_to_index, track_impulses};
use config::VideoStandard;
use drive::{FloppyDisk, ScheduledFloppy};
use floppy_image::{mfm::encode_amiga_sector, DiskImageFormat, FORMATTED_DISK_BYTES};
use machine_loop::floppy as drive;
use packed_disk::{apply_track, collect_tracks, prepared_disk};
use patterns::{circular_writes, labeled_write_with_mixed_tail, trailing_gap_write};

#[test]
fn an_external_drive_publishes_only_valid_payloads_at_separate_collections() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let standard = VideoStandard::Pal;
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    let mut drives = external_drive(prepared_disk(&adf, standard).unwrap()).unwrap();
    let offset = 19 * 11 * 512;
    let mut updated = adf.clone();
    let mut expected_image = adf;
    for (header, payload, expected) in [
        (19, 0x73, Some(0x73)),
        (18, 0xb4, None),
        (19, 0x9e, Some(0x9e)),
    ] {
        write_external_sector(&mut drives, header, payload);
        let tracks = collect_tracks(&mut drives);
        assert_eq!(tracks.len(), 1);
        assert_eq!((tracks[0].drive, tracks[0].surface), (2, 19));
        if let Some(value) = expected {
            expected_image[offset..offset + 512].fill(value);
        }
        assert_eq!(
            apply_track(&format, &mut updated, &tracks[0], standard).unwrap(),
            expected.is_some()
        );
        assert_eq!(updated, expected_image);
    }
    assert!(collect_tracks(&mut drives).is_empty());
}

#[test]
fn an_invalid_overwrite_before_collection_keeps_the_committed_adf() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let standard = VideoStandard::Pal;
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    let mut drives = external_drive(prepared_disk(&adf, standard).unwrap()).unwrap();
    write_external_sector(&mut drives, 19, 0x73);

    let first = collect_tracks(&mut drives.clone());
    assert_eq!(first.len(), 1);
    assert_eq!((first[0].drive, first[0].surface), (2, 19));
    let mut first_image = adf.clone();
    assert!(apply_track(&format, &mut first_image, &first[0], standard).unwrap());
    let mut expected = adf.clone();
    let offset = 19 * 11 * 512;
    expected[offset..offset + 512].fill(0x73);
    assert_eq!(first_image, expected);

    // Both headers were written to physical surface 19, at the same angle.
    write_external_sector(&mut drives, 18, 0xb4);
    assert_eq!(drives.pending_track_count(), Some(1));
    let latest = collect_tracks(&mut drives);
    assert_eq!(latest.len(), 1);
    assert_eq!((latest[0].drive, latest[0].surface), (2, 19));
    let mut committed = adf.clone();
    assert!(!apply_track(&format, &mut committed, &latest[0], standard).unwrap());
    assert_eq!(committed, adf);
    assert!(collect_tracks(&mut drives).is_empty());
}

fn external_drive(disk: FloppyDisk) -> Result<ScheduledFloppy, String> {
    let mut drives = ScheduledFloppy::default();
    drives.set_connections([true, false, true, false])?;
    drives.drive_mut(2).insert_disk(disk);
    drives.drive_mut(2).cylinder = 9;
    capture(&mut drives, |inputs| inputs.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |inputs| inputs.control = 0x5b); // DF2, upper surface, motor on.
    let hz = VideoStandard::Pal.color_clock_hz();
    for _ in 0..hz.div_ceil(2) {
        drives.step_cck();
    }
    assert!(drives.drive(2).is_ready());
    drives.enable_floppy_recording_observer();
    Ok(drives)
}

fn write_external_sector(drives: &mut ScheduledFloppy, header: u8, payload: u8) {
    let hz = VideoStandard::Pal.color_clock_hz();
    assert!((0..=hz / 5).any(|_| {
        let high = drives.pins.index_high;
        drives.step_cck();
        high && !drives.pins.index_high
    }));
    write_cells(drives, &encode_amiga_sector(header, 0, &[payload; 512]));
}

fn write_cells(drive: &mut ScheduledFloppy, raw: &[u8]) {
    capture(drive, |inputs| inputs.write_enable_high = false);
    for &byte in raw {
        for bit in (0..8).rev() {
            for tick in 0..7 {
                capture(drive, |inputs| {
                    inputs.write_data_high = tick != 0 || byte & (1 << bit) == 0
                });
                drive.step_cck();
            }
        }
    }
    capture(drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
}

#[test]
fn circular_track_has_exact_bit_rate_polarity_and_index_without_rounding_drift() {
    for (standard, lap, cells) in [
        (VideoStandard::Pal, 709_379_u64, 101_339_u64),
        (VideoStandard::Ntsc, 715_909_u64, 102_272_u64),
    ] {
        let mut controller = ScheduledFloppy::new(standard);
        controller
            .drive_mut(0)
            .insert_disk(prepared_disk(&vec![0; FORMATTED_DISK_BYTES], standard).unwrap());
        spin_to_index(&mut controller, standard);
        let hz = u64::from(standard.color_clock_hz());
        let mut bits = Vec::new();
        let mut indices = Vec::new();
        let mut releases = Vec::new();
        for turn in 0..2 {
            let mut cell = 1;
            for angle in 1..=lap {
                let tick = turn * lap + angle;
                let high = controller.pins.index_high;
                controller.step_cck();
                if angle == (cell * lap).div_ceil(cells) {
                    bits.push(!controller.pins.read_data_high);
                    cell += 1;
                } else {
                    assert!(controller.pins.read_data_high, "pulse is one sampled CCK");
                }
                if high && !controller.pins.index_high {
                    indices.push(tick);
                } else if !high && controller.pins.index_high {
                    releases.push(tick);
                }
            }
        }
        let cells = cells as usize;
        assert_eq!(bits.len(), 2 * cells);
        assert_eq!(indices, [lap, lap * 2]);
        let width = (hz * 4).div_ceil(1000);
        assert_eq!(releases, [width, lap + width]);
        assert_eq!(&bits[..cells], &bits[cells..]);
        let raw: Vec<u8> = bits[..cells]
            .chunks_exact(8)
            .map(|b| b.iter().fold(0, |v, one| (v << 1) | u8::from(*one)))
            .collect();
        assert_eq!(
            &raw[..16],
            &[
                0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89, 0x44, 0x89, 0x55, 0x2a, 0xaa, 0xa5, 0x55, 0x2a,
                0xaa, 0xa9
            ]
        );
        assert!(raw[11 * 1088..].iter().all(|byte| *byte == 0xaa));
        for sector in 0..11 {
            let start = sector * 1088;
            assert_eq!(&raw[start + 4..start + 8], &[0x44, 0x89, 0x44, 0x89]);
            // Each normal clock is the NOR of adjacent data bits, including joins.
            for bit in ((start + 8) * 8..(start + 1088) * 8).step_by(2) {
                assert_eq!(bits[bit], !(bits[bit - 1] || bits[bit + 1]));
            }
        }
    }
}

#[test]
fn manual_overlay_restores_each_heads_written_samples_and_rebases_the_open_recording() {
    let standard = VideoStandard::Pal;
    let lap = standard.color_clock_hz() / 5;
    let normal = |value| vec![value; FORMATTED_DISK_BYTES];
    let raw = |value| {
        // Two non-byte-aligned surfaces. Unused low bits and allocation padding are defined.
        let mut bytes = b"UAE-1ADF".to_vec();
        bytes.extend([0, 0, 0, 2]);
        for _ in 0..2 {
            bytes.extend([0, 0, 0, 1]);
            bytes.extend(12_604u32.to_be_bytes());
            bytes.extend(100_806u32.to_be_bytes());
        }
        bytes.resize(36 + 12_604, value);
        bytes.resize(36 + 2 * 12_604, 0x36);
        bytes
    };
    let old = [normal(0), raw(0x55), raw(0x22)];
    let current = [normal(0xee), raw(0xaa), raw(0x44)];
    let mut writing = ScheduledFloppy::new(standard);
    writing.set_connections([true, true, true, false]).unwrap();
    for (index, bytes) in old.iter().enumerate() {
        writing
            .drive_mut(index)
            .insert_disk(prepared_disk(bytes, standard).unwrap());
    }
    writing.drive_mut(2).write_protected = true;
    spin_to_index(&mut writing, standard);
    // DF0 already runs. Start DF1 and the protected DF2 at a different angle.
    capture(&mut writing, |inputs| inputs.control = 0x47);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        writing.step_cck();
    }
    capture(&mut writing, |inputs| inputs.control = 0x77);
    assert!((0..=lap).any(|_| {
        let high = writing.pins.index_high;
        writing.step_cck();
        high && !writing.pins.index_high
    }));
    for _ in 0..lap - 40_023 {
        writing.step_cck();
    }
    capture(&mut writing, |inputs| inputs.control = 0x47);
    writing.step_cck();
    writing.enable_floppy_recording_observer();
    let current_tracks = |index: usize| {
        current
            .get(index)
            .map(|data| prepared_disk(data, standard).unwrap().into_tracks())
    };
    let mut expected = ScheduledFloppy::from_state(writing.with_track_storage(current_tracks), 0);
    capture(&mut writing, |inputs| inputs.write_enable_high = false);
    capture(&mut expected, |inputs| inputs.write_enable_high = false);
    // A gate at the connector has contributed nothing before the first physical step.
    assert_eq!(writing.floppy_recording_progress(), Default::default());
    // The gate starts within the final normal sector and finishes within the first.
    // This covers thousands of erased positions and samples already equal to the script.
    for t in 0..51_517 {
        let pulse = (57..51_480).contains(&t) && t % 23 == 1;
        for controller in [&mut writing, &mut expected] {
            capture(controller, |inputs| inputs.write_data_high = !pulse);
            controller.step_cck();
        }
    }
    let captured = writing.floppy_recording_progress();
    let mut restored = ScheduledFloppy::from_state(writing.with_track_storage(current_tracks), 0);
    assert!(restored.tracks(0) != expected.tracks(0));
    assert!(restored.tracks(1) != expected.tracks(1));
    let saved_pins_and_mechanics = restored.with_track_storage(|_| ());
    restored.enable_floppy_recording_observer();
    restored.restore_manual_recording_progress(captured);
    assert_eq!(
        saved_pins_and_mechanics,
        restored.with_track_storage(|_| ())
    );
    // All samples and their neighbors, the second surface and other drives match
    // a replay of exactly the scripted ticks on the current disks, before any step.
    assert!(restored.drives() == expected.drives());
    assert!(collect_tracks(&mut restored).is_empty());
    assert!(collect_tracks(&mut expected).is_empty());
    for controller in [&mut restored, &mut expected, &mut writing] {
        capture(controller, |inputs| inputs.write_enable_high = true);
        controller.step_cck();
    }
    assert!(restored.drives() == expected.drives());
    assert!(
        collect_tracks(&mut expected).is_empty(),
        "disabled observation"
    );
    let format = DiskImageFormat::from_bytes(&current[1]).unwrap();
    let records = collect_tracks(&mut restored);
    assert_eq!(
        records
            .iter()
            .map(|record| (record.drive, record.surface))
            .collect::<Vec<_>>(),
        [(0, 0), (1, 0)]
    );
    let mut published = current[1].clone();
    assert!(apply_track(&format, &mut published, &records[1], standard).unwrap());
    assert_eq!(&published[24..36], &current[1][24..36]);
    assert_eq!(&published[36 + 12_668..], &current[1][36 + 12_604..]);
    assert!(collect_tracks(&mut restored).is_empty());

    // Installing state without explicit progress drops the previous run's pending changes.
    writing.restore_floppy_recording_progress(Default::default());
    assert!(collect_tracks(&mut writing).is_empty());
}

fn drive_at_index(adf: &[u8], standard: VideoStandard) -> Result<ScheduledFloppy, String> {
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(adf, standard)?);
    spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();
    Ok(drive)
}

fn record_dma_pattern(
    drive: &mut ScheduledFloppy,
    standard: VideoStandard,
    first_tick: u32,
    raw: &[u8],
) -> Result<(), &'static str> {
    for _ in 1..first_tick {
        drive.step_cck();
    }
    write_cells(drive, raw);
    let track = drive
        .tracks(0)
        .as_ref()
        .and_then(|tracks| tracks.first())
        .ok_or("missing first track in the DMA recording fixture")?;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    for (byte_index, byte) in raw.iter().enumerate() {
        for offset in 0..56 {
            let tick = (first_tick + byte_index as u32 * 56 + offset) % turn;
            let pulse = offset % 7 == 0 && byte & (0x80 >> (offset / 7)) != 0;
            assert_eq!(track.pulse_at(tick, hz), pulse, "CCK {tick}");
        }
    }
    Ok(())
}

#[test]
fn labeled_recording_changes_only_sector_zero_and_keeps_its_exact_final_bytes() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let standard = VideoStandard::Pal;
    let mut drive = drive_at_index(&adf, standard).unwrap();
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    // The corresponding DMA recording starts 213 CCK after INDEX.
    let raw = labeled_write_with_mixed_tail();
    record_dma_pattern(&mut drive, standard, 213, &raw).unwrap();
    let records = collect_tracks(&mut drive);
    let mut data = [0xa5; 512];
    data[510..].copy_from_slice(&[0x16, 0xf3]);
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].drive, records[0].surface), (0, 0));
    let fixture = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    let end = 213 + raw.len() as u32 * 56;
    let in_gate = |tick| (213..end).contains(&tick);
    let mut expected = Vec::new();
    for bit in 0..101_339_u64 {
        let tick = ((bit + 1) * 709_379).div_ceil(101_339) % 709_379;
        let one = fixture
            .get(bit as usize / 8)
            .map_or(bit % 2 == 0, |byte| *byte & (0x80 >> (bit % 8)) != 0);
        if one && !in_gate(tick as u32) {
            expected.push(tick as u32);
        }
    }
    for (offset, byte) in raw.iter().enumerate() {
        for bit in 0..8 {
            if byte & (0x80 >> bit) != 0 {
                expected.push(213 + (offset as u32 * 8 + bit) * 7);
            }
        }
    }
    expected.sort_unstable();
    let live_track = &drive.tracks(0).as_ref().unwrap()[0];
    assert_eq!(
        track_impulses(live_track, standard.color_clock_hz()),
        expected
    );
    assert_eq!(records[0].bit_count, 101_339);
    assert_eq!(records[0].impulse_positions(), expected);
    let mut updated = adf.clone();
    assert!(apply_track(&format, &mut updated, &records[0], standard).unwrap());
    assert_eq!(&updated[..512], &data);
    assert_eq!(&updated[512..], &adf[512..]);
}

#[test]
fn circular_recordings_validate_labels_checksums_and_unique_sector_numbers() {
    let standard = VideoStandard::Ntsc;
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    adf[11 * 512..12 * 512].fill(0x71);
    let drive = drive_at_index(&adf, standard).unwrap();
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    // The NTSC gate begins in the gap 587 CCK before the next INDEX.
    let first_tick = standard.color_clock_hz() / 5 - 587;
    for (raw, expected) in circular_writes().iter().zip([Some(0x59), None, None, None]) {
        let mut candidate = drive.clone();
        record_dma_pattern(&mut candidate, standard, first_tick, raw).unwrap();
        let tracks = collect_tracks(&mut candidate);
        assert_eq!(tracks.len(), 1);
        let track = &tracks[0];
        assert_eq!((track.drive, track.surface), (0, 0));
        let mut current = adf.clone();
        assert_eq!(
            apply_track(&format, &mut current, track, standard).unwrap(),
            expected.is_some()
        );
        let mut expected_image = adf.clone();
        if let Some(payload) = expected {
            expected_image[..512].fill(payload);
        }
        assert_eq!(current, expected_image);
    }
}

#[test]
fn a_recording_with_overwritten_headers_and_a_trailing_gap_updates_only_sector_zero() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let standard = VideoStandard::Pal;
    let mut drive = drive_at_index(&adf, standard).unwrap();
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    record_dma_pattern(&mut drive, standard, 213, &trailing_gap_write()).unwrap();
    let records = collect_tracks(&mut drive);
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].drive, records[0].surface), (0, 0));
    let mut updated = adf.clone();
    assert!(apply_track(&format, &mut updated, &records[0], standard).unwrap());
    assert_eq!(&updated[..512], &[0x93; 512]);
    assert_eq!(&updated[512..], &adf[512..]);
}

#[test]
fn prepared_sector_tracks_distribute_cells_from_index_to_index() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let prefix = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    for (standard, lap, count, aperture) in [
        (VideoStandard::Pal, 709_379_u64, 101_339_u64, 14_188),
        (VideoStandard::Ntsc, 715_909_u64, 102_272_u64, 14_319),
    ] {
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(prepared_disk(&adf, standard).unwrap());
        spin_to_index(&mut drive, standard);
        let boundary = |cell: u64| (cell * lap).div_ceil(count);
        assert_eq!(boundary(1), 8);
        assert_eq!(boundary(count), lap);
        let one = |bit: usize| {
            prefix
                .get(bit / 8)
                .map_or(bit % 2 == 0, |byte| *byte & (0x80 >> (bit % 8)) != 0)
        };
        assert_eq!(!drive.pins.read_data_high, one(count as usize - 1));
        for _ in 0..2 {
            let mut cell = 1;
            for tick in 1..=lap {
                drive.step_cck();
                let expected_pulse = tick == boundary(cell) && {
                    let pulse = one(cell as usize - 1);
                    cell += 1;
                    pulse
                };
                assert_eq!(
                    !drive.pins.read_data_high, expected_pulse,
                    "{standard:?} transition at {tick}"
                );
                assert_eq!(!drive.pins.index_high, tick < aperture || tick == lap);
            }
        }
    }
}

#[test]
fn packed_track_collection_ignores_invalid_circular_sectors() {
    let standard = VideoStandard::Ntsc;
    let mut image = vec![0; FORMATTED_DISK_BYTES];
    image[11 * 512..12 * 512].fill(0x71);
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&image, standard).unwrap());
    drive.enable_floppy_recording_observer();
    spin_to_index(&mut drive, standard);

    let format = DiskImageFormat::from_bytes(&image).unwrap();
    let first_tick = 715_909 - 587;
    for (raw, expected) in circular_writes().iter().zip([Some(0x59), None, None, None]) {
        let mut candidate = drive.clone();
        record_dma_pattern(&mut candidate, standard, first_tick, raw).unwrap();
        let tracks = collect_tracks(&mut candidate);
        assert_eq!(tracks.len(), 1);
        let track = &tracks[0];
        assert_eq!((track.drive, track.surface), (0, 0));
        let mut current = image.clone();
        assert_eq!(
            apply_track(&format, &mut current, track, standard).unwrap(),
            expected.is_some()
        );
        let mut expected_image = image.clone();
        if let Some(payload) = expected {
            expected_image[..512].fill(payload);
        }
        assert_eq!(current, expected_image);
    }
}
