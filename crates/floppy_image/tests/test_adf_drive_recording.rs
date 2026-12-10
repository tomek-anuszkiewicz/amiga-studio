//! Ordinary ADF recordings and prepared media through the drive controller.

#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "../../machine_loop/tests/floppy_media_dma/patterns.rs"]
mod patterns;
#[path = "support/recording.rs"]
mod recording;

use common::{capture, spin_to_index};
use config::VideoStandard;
use drive::{MagneticRecordings, ScheduledFloppy};
use floppy as drive;
use floppy_image::{mfm::encode_amiga_sector, prepare_adf, DiskImageFormat, FORMATTED_DISK_BYTES};
use patterns::{circular_writes, labeled_write_with_mixed_tail, trailing_gap_write};
use recording::{RecordedSector, RecordingFormat};

#[test]
fn an_external_drive_reports_only_its_valid_new_payloads_in_gate_order() {
    let mut drives = ScheduledFloppy::default();
    drives.set_connections([true, false, true, false]).unwrap();
    let adf = vec![0; FORMATTED_DISK_BYTES];
    drives.drive_mut(2).insert_disk(prepare_adf(&adf).unwrap());
    drives.drive_mut(2).cylinder = 9;
    capture(&mut drives, |inputs| inputs.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |inputs| inputs.control = 0x5b); // DF2, upper surface, motor on.
    let hz = config::VideoStandard::Pal.color_clock_hz();
    for _ in 0..hz.div_ceil(2) {
        drives.step_cck();
    }
    assert!(drives.drive(2).is_ready());
    drives.enable_floppy_recording_observer();
    for (surface, payload) in [(19, 0x73), (18, 0xb4), (19, 0x9e)] {
        // Start each recording at the same angular position on surface 19.
        assert!((0..=hz / 5).any(|_| {
            let high = drives.pins.index_high;
            drives.step_cck();
            high && !drives.pins.index_high
        }));
        let raw = encode_amiga_sector(surface, 0, &[payload; 512]);
        capture(&mut drives, |inputs| inputs.write_enable_high = false);
        for byte in raw {
            for bit in (0..8).rev() {
                for tick in 0..7 {
                    capture(&mut drives, |inputs| {
                        inputs.write_data_high = tick != 0 || byte & (1 << bit) == 0
                    });
                    drives.step_cck();
                }
            }
        }
        capture(&mut drives, |inputs| inputs.write_enable_high = true);
        drives.step_cck();
    }
    let format = RecordingFormat::from_bytes(&adf).unwrap();
    let recordings = drives
        .take_floppy_recordings()
        .map(|gate| format.interpret(gate));
    assert_eq!(recordings.len(), 3);
    let mut updated = adf.clone();
    let offset = 19 * 11 * 512;
    let mut expected_image = adf;
    for (record, expected) in recordings.into_iter().zip([Some(0x73), None, Some(0x9e)]) {
        assert_eq!(record.drive, 2);
        if let Some(value) = expected {
            expected_image[offset..offset + 512].fill(value);
            assert_eq!(
                record.sectors,
                [RecordedSector {
                    track: 19,
                    sector: 0,
                    data: [value; 512]
                }]
            );
        } else {
            assert!(
                record.sectors.is_empty(),
                "valid checksum for the wrong surface"
            );
        }
        record.apply_to(&mut updated).unwrap();
        assert_eq!(updated, expected_image);
    }
    assert!(drives.take_floppy_recordings().is_empty());
}

#[test]
fn circular_track_has_exact_bit_rate_polarity_and_index_without_rounding_drift() {
    for standard in [config::VideoStandard::Pal, config::VideoStandard::Ntsc] {
        let mut controller = ScheduledFloppy::new(standard);
        controller
            .drive_mut(0)
            .insert_disk(prepare_adf(&vec![0; FORMATTED_DISK_BYTES]).unwrap());
        spin_to_index(&mut controller, standard);
        let hz = u64::from(standard.color_clock_hz());
        let mut bits = Vec::new();
        let mut indices = Vec::new();
        let mut releases = Vec::new();
        let mut cells = 0;
        for tick in 1..=hz * 2 / 5 {
            let high = controller.pins.index_high;
            controller.step_cck();
            let elapsed_cells = tick * 500_000 / hz;
            if elapsed_cells != cells {
                cells = elapsed_cells;
                bits.push(!controller.pins.read_data_high);
            } else {
                assert!(controller.pins.read_data_high, "pulse is one sampled CCK");
            }
            if high && !controller.pins.index_high {
                indices.push(tick);
            } else if !high && controller.pins.index_high {
                releases.push(tick);
            }
        }
        assert_eq!(bits.len(), 200_000);
        assert_eq!(indices, [hz / 5, hz * 2 / 5]);
        let width = (hz * 4).div_ceil(1000);
        assert_eq!(releases, [width, hz / 5 + width]);
        assert_eq!(&bits[..100_000], &bits[100_000..]);
        let raw: Vec<u8> = bits[..100_000]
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
    let standard = config::VideoStandard::Pal;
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
            .insert_disk(prepare_adf(bytes).unwrap());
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
            .map(|data| prepare_adf(data).unwrap().into_tracks())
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
    assert!(restored.take_floppy_recordings().is_empty());
    assert!(expected.take_floppy_recordings().is_empty());
    for controller in [&mut restored, &mut expected, &mut writing] {
        capture(controller, |inputs| inputs.write_enable_high = true);
        controller.step_cck();
    }
    assert!(restored.drives() == expected.drives());
    assert!(
        expected.take_floppy_recordings().is_empty(),
        "disabled observation"
    );
    let formats = current
        .each_ref()
        .map(|bytes| RecordingFormat::from_bytes(bytes).unwrap());
    let records = restored
        .take_floppy_recordings()
        .map(|gate| formats[gate.drive()].interpret(gate));
    assert_eq!(records.iter().map(|r| r.drive).collect::<Vec<_>>(), [0, 1]);
    assert!(records[1].raw.is_some());
    let mut published = current[1].clone();
    records[1].apply_to(&mut published).unwrap();
    assert!(published != current[1]);
    assert_eq!(&published[36 + 12_604..], &current[1][36 + 12_604..]);
    assert!(restored.take_floppy_recordings().is_empty());

    // Installing state without explicit progress drops the previous run's queue.
    writing.restore_floppy_recording_progress(Default::default());
    assert!(writing.take_floppy_recordings().is_empty());
}

fn drive_at_index(adf: &[u8], standard: VideoStandard) -> Result<ScheduledFloppy, String> {
    let mut drive = ScheduledFloppy::new(standard);
    drive.drive_mut(0).insert_disk(prepare_adf(adf)?);
    spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();
    Ok(drive)
}

fn record_dma_pattern(
    mut drive: ScheduledFloppy,
    first_tick: u32,
    raw: &[u8],
) -> MagneticRecordings {
    for _ in 1..first_tick {
        drive.step_cck();
    }
    // Paula supplies one pulse per set bit at the start of its seven-CCK bit cell.
    capture(&mut drive, |inputs| inputs.write_enable_high = false);
    for &byte in raw {
        for bit in (0..8).rev() {
            for tick in 0..7 {
                capture(&mut drive, |inputs| {
                    inputs.write_data_high = tick != 0 || byte & (1 << bit) == 0;
                });
                drive.step_cck();
            }
        }
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
    let closed = drive.take_floppy_recordings();
    assert_eq!(
        closed.clone().map(|gate| (gate.first_tick(), gate.count())),
        [(first_tick, raw.len() as u32 * 8 * 7)]
    );
    closed
}

#[test]
fn labeled_recording_changes_only_sector_zero_and_keeps_its_exact_final_bytes() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let drive = drive_at_index(&adf, VideoStandard::Pal).unwrap();
    let format = RecordingFormat::from_bytes(&adf).unwrap();
    // The corresponding DMA recording starts 213 CCK after INDEX.
    let records = record_dma_pattern(drive, 213, &labeled_write_with_mixed_tail())
        .map(|gate| format.interpret(gate));
    let mut data = [0xa5; 512];
    data[510..].copy_from_slice(&[0x16, 0xf3]);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].drive, 0);
    assert_eq!(
        records[0].sectors,
        [RecordedSector {
            track: 0,
            sector: 0,
            data
        }]
    );
    let mut updated = adf.clone();
    records[0].apply_to(&mut updated).unwrap();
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
    let recording_format = RecordingFormat::from_bytes(&adf).unwrap();
    // The NTSC gate begins in the gap 587 CCK before the next INDEX.
    let first_tick = standard.color_clock_hz() / 5 - 587;
    for (raw, expected) in circular_writes().iter().zip([Some(0x59), None, None, None]) {
        let closed = record_dma_pattern(drive.clone(), first_tick, raw);
        let snapshots = closed.clone().into_snapshots();
        let records = closed.map(|gate| recording_format.interpret(gate));
        assert_eq!(records.len(), 1);
        if let Some(payload) = expected {
            assert_eq!(
                records[0].sectors,
                [RecordedSector {
                    track: 0,
                    sector: 0,
                    data: [payload; 512]
                }]
            );
        } else {
            assert!(
                records[0].sectors.is_empty(),
                "label-only, corrupt or duplicate recording must retain the ADF"
            );
        }
        assert_eq!(snapshots.len(), 1);
        let snapshot = &snapshots[0];
        assert_eq!((snapshot.drive(), snapshot.surface()), (0, 0));
        let mut current = adf.clone();
        format
            .apply_track_snapshot(
                &mut current,
                snapshot.surface(),
                snapshot.clock_hz(),
                snapshot.impulse_positions(),
            )
            .unwrap();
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
    let drive = drive_at_index(&adf, VideoStandard::Pal).unwrap();
    let format = RecordingFormat::from_bytes(&adf).unwrap();
    let records =
        record_dma_pattern(drive, 213, &trailing_gap_write()).map(|gate| format.interpret(gate));
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].sectors,
        [RecordedSector {
            track: 0,
            sector: 0,
            data: [0x93; 512]
        }]
    );
}
