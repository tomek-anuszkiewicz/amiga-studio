mod common;
use common::capture;

use floppy::{ScheduledFloppy, FORMATTED_DISK_BYTES};

fn spin_to_index(controller: &mut ScheduledFloppy, standard: config::VideoStandard) {
    capture(controller, |inputs| inputs.control = 0x7f);
    controller.step_cck();
    capture(controller, |inputs| inputs.control = 0x77);
    let hz = standard.color_clock_hz();
    for _ in 0..hz.div_ceil(2) {
        controller.step_cck();
    }
    assert!(controller.drive(0).is_ready());
    let found_index = (0..hz / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    });
    assert!(found_index, "no INDEX crossing at full speed");
}

#[test]
fn an_external_drive_reports_only_its_valid_new_payloads_in_gate_order() {
    let mut drives = ScheduledFloppy::default();
    drives.set_connections([true, false, true, false]).unwrap();
    let adf = vec![0; FORMATTED_DISK_BYTES];
    assert!(drives.drive_mut(2).insert_disk(&adf));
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
        let raw = floppy::encode_amiga_sector(surface, 0, &[payload; 512]);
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
    let recordings = drives.take_floppy_recordings();
    assert_eq!(recordings.len(), 3);
    for (record, expected) in recordings.into_iter().zip([Some(0x73), None, Some(0x9e)]) {
        assert_eq!(record.drive, 2);
        if let Some(value) = expected {
            assert_eq!(
                record.sectors,
                [floppy::RecordedSector {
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
    }
    assert!(drives.take_floppy_recordings().is_empty());
}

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
    assert_eq!(floppy::decode_amiga_sector(&raw), Ok((0, 0, [0; 512])));
    let mut header = raw.clone();
    header[11] ^= 1;
    assert_eq!(
        floppy::decode_amiga_sector(&header),
        Err(floppy::MfmError::HeaderChecksumMismatch)
    );
    let mut data = raw.clone();
    data[64] ^= 1;
    assert_eq!(
        floppy::decode_amiga_sector(&data),
        Err(floppy::MfmError::DataChecksumMismatch)
    );
    let mut invalid = raw.clone();
    invalid[8] ^= 0x40;
    assert_eq!(
        floppy::decode_amiga_sector(&invalid),
        Err(floppy::MfmError::InvalidFormat)
    );
    assert_eq!(
        floppy::decode_amiga_sector(&raw[..100]),
        Err(floppy::MfmError::BufferTooShort)
    );
    // The leading preamble moves sync to byte four: a nearly complete body is short too.
    assert_eq!(
        floppy::decode_amiga_sector(&raw[..1087]),
        Err(floppy::MfmError::BufferTooShort)
    );
    raw[4..8].fill(0xaa);
    assert_eq!(
        floppy::decode_amiga_sector(&raw),
        Err(floppy::MfmError::SyncNotFound)
    );
}

#[test]
fn sector_and_gap_clock_joins_follow_a_final_payload_one() {
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    for sector in adf.chunks_exact_mut(512) {
        sector[511] = 1;
    }
    let standard = config::VideoStandard::Pal;
    let mut controller = ScheduledFloppy::new(standard);
    assert!(controller.drive_mut(0).insert_disk(&adf));
    spin_to_index(&mut controller, standard);
    let hz = u64::from(standard.color_clock_hz());
    let mut bits = Vec::new();
    for tick in 1..=hz / 5 {
        controller.step_cck();
        if tick * 500_000 / hz != (tick - 1) * 500_000 / hz {
            bits.push(!controller.pins.read_data_high);
        }
    }
    let bytes: Vec<u8> = bits
        .chunks_exact(8)
        .map(|b| b.iter().fold(0, |v, one| (v << 1) | u8::from(*one)))
        .collect();
    assert_eq!(bytes.len(), 12_500);
    for sector in 1..=11 {
        assert_eq!(bytes[sector * 1088 - 1], 0xa9);
        assert_eq!(
            bytes[sector * 1088],
            0x2a,
            "preceding one suppresses next clock"
        );
    }
    assert_eq!(bytes[0], 0xaa, "gap-to-track wrap follows zero");
}

#[test]
fn electronic_reset_retains_mounted_media_and_head_position() {
    let mut controller = ScheduledFloppy::new(config::VideoStandard::Pal);
    assert!(controller
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    let inserted = controller.clone();
    assert!(!controller.drive_mut(0).insert_disk(&[0; 12]));
    assert_eq!(
        controller.drive(0),
        inserted.drive(0),
        "invalid insertion retains usable media"
    );
    controller.drive_mut(0).cylinder = 17;
    controller.drive_mut(0).write_protected = true;
    controller.reset();
    assert!(controller.drive(0).disk_inserted);
    assert_eq!(controller.drive(0).cylinder, 17);
    assert!(controller.drive(0).write_protected);
}

#[test]
fn exchanging_prepared_disks_moves_write_protection_without_moving_the_head() {
    let mut controller = ScheduledFloppy::new(config::VideoStandard::Pal);
    controller
        .set_connections([true, true, false, false])
        .unwrap();
    assert!(controller
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    controller.drive_mut(0).write_protected = true;
    controller.drive_mut(0).cylinder = 17;
    controller.drive_mut(1).cylinder = 4;

    let disk = controller.drive_mut(0).replace_disk(None);
    assert!(disk.is_some());
    assert!(controller.drive_mut(1).replace_disk(disk).is_none());
    assert!(!controller.drive(0).disk_inserted);
    assert!(controller.drive(1).disk_inserted && controller.drive(1).write_protected);
    assert_eq!(controller.drive(0).cylinder, 17);
    assert_eq!(controller.drive(1).cylinder, 4);
}

#[test]
fn circular_track_has_exact_bit_rate_polarity_and_index_without_rounding_drift() {
    for standard in [config::VideoStandard::Pal, config::VideoStandard::Ntsc] {
        let mut controller = ScheduledFloppy::new(standard);
        assert!(controller
            .drive_mut(0)
            .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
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
fn deselection_and_side_changes_keep_spindle_phase_and_eject_releases_output() {
    let mut reference = ScheduledFloppy::new(config::VideoStandard::Pal);
    assert!(reference
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    spin_to_index(&mut reference, config::VideoStandard::Pal);
    for _ in 0..137 {
        reference.step_cck();
    }
    let mut switched = reference.clone();
    capture(&mut switched, |inputs| inputs.control = 0x7f);
    for _ in 0..91 {
        reference.step_cck();
        switched.step_cck();
        assert!(switched.pins.read_data_high);
        assert!(switched.drive(0).motor_on);
    }
    capture(&mut switched, |inputs| inputs.control = 0x73);
    switched.step_cck();
    reference.step_cck();
    capture(&mut switched, |inputs| inputs.control = 0x77);
    for _ in 0..355 {
        reference.step_cck();
        switched.step_cck();
    }
    for _ in 0..250 {
        reference.step_cck();
        switched.step_cck();
        assert_eq!(switched.pins.read_data_high, reference.pins.read_data_high);
    }
    while switched.pins.read_data_high {
        switched.step_cck();
        reference.step_cck();
    }
    switched.drive_mut(0).eject_disk();
    switched.step_cck();
    reference.step_cck();
    assert!(switched.pins.read_data_high);
    assert!(switched.pins.index_high);
    assert!(!switched.drive(0).disk_inserted);
    assert!(!switched.drive_mut(0).insert_disk(&[0; 12]));
    assert!(!switched.drive(0).disk_inserted);
    for _ in 0..3_500 {
        switched.step_cck();
        reference.step_cck();
    }
    assert!(switched
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    assert!(switched.drive(0).is_ready());
    assert!(
        switched.drive(0) == reference.drive(0),
        "reinsertion changed the speed or angular position"
    );
}

#[test]
fn sector_has_preamble_and_independent_masked_checksums() {
    let mut data = [0u8; 512];
    data[..4].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    let sector = floppy::encode_amiga_sector(0, 0, &data);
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

#[test]
fn a_write_pulse_before_angular_advance_is_preserved() {
    let mut drive = ScheduledFloppy::default();
    assert!(drive
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    assert!(drive.recording_storage().is_none());
    drive.set_connections([true, true, false, false]).unwrap();
    assert!(drive
        .drive_mut(1)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    drive.drive_mut(1).write_protected = true;
    let original = drive.tracks(0).as_ref().unwrap()[0].clone();
    capture(&mut drive, |inputs| inputs.control = 0x7f);
    drive.step_cck();

    // The first two ticks of spin-up cannot advance one nominal CCK of rotation.
    capture(&mut drive, |inputs| {
        inputs.control = 0x67;
        inputs.write_enable_high = false;
        inputs.write_data_high = false;
    });
    drive.step_cck();
    assert_eq!(drive.take_activity(), [true, false, false, false]);
    assert!(drive.tracks(1).as_ref().unwrap()[0] == original);
    let recorded = drive.tracks(0).as_ref().unwrap()[0].clone();
    assert!(
        recorded != original,
        "the pulse must reach the track during spin-up"
    );

    // A second pulse writes the same stationary position and still qualifies.
    drive.step_cck();
    assert!(drive.tracks(0).as_ref().unwrap()[0] == recorded);
    assert_eq!(drive.take_activity(), [true, false, false, false]);
    capture(&mut drive, |inputs| inputs.write_data_high = true);
    drive.step_cck();
    assert_eq!(drive.take_activity(), [false; 4]);
    assert!(
        drive.tracks(0).as_ref().unwrap()[0] == recorded,
        "the write head has swept no new position to erase"
    );
}

#[test]
fn partial_write_crosses_index_and_preserves_every_other_angular_sample() {
    let standard = config::VideoStandard::Pal;
    let lap = standard.color_clock_hz() / 5;
    let mut original = ScheduledFloppy::new(standard);
    assert!(original.set_connections([true, true, false, false]).is_ok());
    let adf = vec![0; FORMATTED_DISK_BYTES];
    for index in 0..2 {
        assert!(original.drive_mut(index).insert_disk(&adf));
    }
    spin_to_index(&mut original, standard);
    for _ in 0..lap - 31 {
        original.step_cck();
    }
    original.take_activity();
    let mut writable = original.clone();
    let mut protected = original.clone();
    protected.drive_mut(0).write_protected = true;
    let mut empty = original.clone();
    empty.drive_mut(0).eject_disk();
    // The gate opens and closes inside two different bytes around sector zero.
    let interval = 9..53;
    let pulses = [9, 22, 37, 51];
    let mut expected = Vec::new();
    for tick in 0..lap {
        original.step_cck();
        expected.push(!original.pins.read_data_high);
        for drive in [&mut writable, &mut protected, &mut empty] {
            capture(drive, |inputs| {
                inputs.write_enable_high = !interval.contains(&tick);
                inputs.write_data_high = !pulses.contains(&tick);
            });
            drive.step_cck();
        }
        let written = interval.contains(&tick);
        assert_eq!(
            writable.take_activity()[0],
            written || !writable.pins.read_data_high,
            "accepted sample at {tick}"
        );
        assert_eq!(
            protected.take_activity()[0],
            !protected.pins.read_data_high,
            "protected surface at {tick}"
        );
        assert_eq!(empty.take_activity(), [false; 4]);
        if tick == 30 {
            assert!(!writable.pins.index_high);
        }
    }
    assert!(empty.drive_mut(0).insert_disk(&adf));
    assert_eq!(empty.drive(0), original.drive(0));
    for (tick, baseline) in expected.into_iter().enumerate() {
        let tick = tick as u32;
        let replaced = if interval.contains(&tick) {
            pulses.contains(&tick)
        } else {
            baseline
        };
        writable.step_cck();
        protected.step_cck();
        assert_eq!(
            !writable.pins.read_data_high, replaced,
            "write sample {tick}"
        );
        assert_eq!(
            !protected.pins.read_data_high, baseline,
            "protected sample {tick}"
        );
    }
    assert_eq!(writable.drive(1), original.drive(1));
    capture(&mut writable, |inputs| inputs.control = 0x73);
    capture(&mut original, |inputs| inputs.control = 0x73);
    for _ in 0..lap {
        writable.step_cck();
        original.step_cck();
        assert_eq!(writable.pins.read_data_high, original.pins.read_data_high);
    }
}

#[test]
fn manual_overlay_restores_each_heads_written_samples_and_rebases_the_open_recording() {
    use floppy::FloppyDisk;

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
        assert!(writing.drive_mut(index).insert_disk(bytes));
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
            .map(|data| FloppyDisk::from_adf(data).unwrap().into_tracks())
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
    let records = restored.take_floppy_recordings();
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

#[test]
fn each_step_travels_for_three_ms_and_the_last_head_settles_for_fifteen_ms() {
    let standard = config::VideoStandard::Pal;
    let mut start = ScheduledFloppy::new(standard);
    assert!(start
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    spin_to_index(&mut start, standard);
    capture(&mut start, |inputs| inputs.control = 0x75); // Set inward direction separately.
    for _ in 0..10 {
        start.step_cck();
    }
    let travel = 10_641;
    let settle = 53_204;
    for intervals in [
        &[][..],
        &[12_000, 12_000, 12_000],
        &[12_000, 18_000, 12_000],
    ] {
        let mut drive = start.clone();
        capture(&mut drive, |inputs| inputs.control = 0x74);
        for _ in 0..10 {
            drive.step_cck();
        }
        let mut elapsed = 0;
        for step in 0..=intervals.len() {
            capture(&mut drive, |inputs| inputs.control = 0x75); // Release STEP to start this movement.
            let duration = intervals.get(step).copied().unwrap_or(travel + settle);
            for tick in 1..=duration {
                drive.step_cck();
                elapsed += 1;
                assert_eq!(
                    drive.drive(0).cylinder as usize,
                    step + usize::from(tick >= travel)
                );
                assert!(drive.drive(0).is_ready());
                if tick < travel + settle {
                    assert!(drive.pins.read_data_high);
                }
                if step < intervals.len() && tick == duration - 10 {
                    capture(&mut drive, |inputs| inputs.control = 0x74);
                }
            }
        }
        assert_eq!(elapsed, intervals.iter().sum::<u32>() + travel + settle);
        assert!((0..40).any(|_| {
            drive.step_cck();
            !drive.pins.read_data_high
        }));
    }
}

#[test]
fn index_and_fractional_spindle_phase_continue_through_a_seek() {
    let standard = config::VideoStandard::Pal;
    let mut reference = ScheduledFloppy::new(standard);
    assert!(reference
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    spin_to_index(&mut reference, standard);
    capture(&mut reference, |inputs| inputs.control = 0x75); // Inward direction, STEP released.
    let ticks_to_index = 5_000;
    for _ in 0..standard.color_clock_hz() / 5 - ticks_to_index {
        reference.step_cck();
    }
    let mut stepped = reference.clone();
    capture(&mut stepped, |inputs| inputs.control = 0x74);
    let index_width = (standard.color_clock_hz() * 4).div_ceil(1_000);
    for tick in 1..=64_000 {
        if tick == 11 {
            capture(&mut stepped, |inputs| inputs.control = 0x75);
        }
        reference.step_cck();
        stepped.step_cck();
        let inside_index = (ticks_to_index..ticks_to_index + index_width).contains(&tick);
        assert_eq!(!stepped.pins.index_high, inside_index);
        assert_eq!(stepped.pins.index_high, reference.pins.index_high);
        if tick == ticks_to_index {
            assert_eq!(stepped.drive(0).cylinder, 0, "INDEX starts during travel");
        }
        if tick == ticks_to_index + index_width {
            assert_eq!(stepped.drive(0).cylinder, 1, "INDEX ends after arrival");
        }
    }
    // Only cylinder and CHANGE should differ once settling is complete.
    assert_eq!(reference.drive(0).cylinder, 0);
    assert!(reference.drive(0).disk_change_flip_flop);
    reference.drive_mut(0).cylinder = 1;
    reference.drive_mut(0).disk_change_flip_flop = false;
    assert!(
        stepped.drive(0) == reference.drive(0),
        "seek changed the final spindle phase or medium"
    );
}

#[test]
fn side_and_write_recovery_delay_only_the_read_signal() {
    let standard = config::VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    assert!(drive
        .drive_mut(0)
        .insert_disk(&vec![0; FORMATTED_DISK_BYTES]));
    spin_to_index(&mut drive, standard);
    capture(&mut drive, |inputs| inputs.control = 0x73);
    for _ in 1..355 {
        // The switch is sampled on the first CCK.
        drive.step_cck();
        assert!(drive.pins.read_data_high);
        assert!(drive.drive(0).is_ready());
    }
    assert!((0..40).any(|_| {
        drive.step_cck();
        !drive.pins.read_data_high
    }));
    capture(&mut drive, |inputs| inputs.write_enable_high = false);
    for _ in 0..60 {
        drive.step_cck();
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    for _ in 0..4_257 {
        // 1.2 ms from gate release.
        drive.step_cck();
        assert!(drive.pins.read_data_high);
        assert!(drive.drive(0).is_ready());
    }
    assert!((0..40).any(|_| {
        drive.step_cck();
        !drive.pins.read_data_high
    }));
}
