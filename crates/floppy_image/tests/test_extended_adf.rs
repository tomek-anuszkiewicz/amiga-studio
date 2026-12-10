#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/extended_adf.rs"]
mod extended_adf;
#[path = "support/recording.rs"]
mod recording;
#[path = "support/track_recording.rs"]
mod track_recording;

use common::capture;

use config::VideoStandard;
use drive::ScheduledFloppy;
use floppy as drive;
use floppy_image::{
    mfm::decode_amiga_sector, prepare_adf, validate_adf, DiskImageFormat, FORMATTED_DISK_BYTES,
};
use recording::RecordingFormat;
use track_recording::{bit, next_index, nominal_index, read_one_turn, set_bit, take_changes};

use extended_adf::{image, malformed_images};

#[test]
fn a_later_complete_raw_track_includes_an_earlier_uncommitted_change() {
    let standard = VideoStandard::Pal;
    let turn = standard.color_clock_hz() / 5;
    let other = (1, 9, vec![0x10, 0xf7]);
    let original = image(&[(1, 16, vec![0, 0x09, 0xd7, 0x65]), other.clone()]);
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepare_adf(&original).unwrap());
    drive.enable_floppy_recording_observer();
    nominal_index(&mut drive, standard);

    let mut at = 0;
    for pulse_at in [turn.div_ceil(16) + 1, (2 * turn).div_ceil(16) - 1] {
        for _ in at + 1..pulse_at {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = false;
        });
        drive.step_cck();
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        at = pulse_at + 1;
    }

    let snapshots = drive.take_floppy_recordings().into_snapshots();
    assert_eq!(snapshots.len(), 2);
    let first = turn.div_ceil(16) + 1;
    let second = (2 * turn).div_ceil(16) - 1;
    let untouched = (13 * turn).div_ceil(16);
    assert_eq!(snapshots[0].impulse_positions(), &[0, first, untouched]);
    assert_eq!(
        snapshots[1].impulse_positions(),
        &[0, first, second, untouched]
    );
    let format = DiskImageFormat::from_bytes(&original).unwrap();
    let mut first_commit = original.clone();
    let first_snapshot = &snapshots[0];
    format
        .apply_track_snapshot(
            &mut first_commit,
            first_snapshot.surface(),
            first_snapshot.clock_hz(),
            first_snapshot.impulse_positions(),
        )
        .unwrap();
    assert_eq!(
        first_commit,
        image(&[(1, 16, vec![0x80, 0x09, 0xd7, 0x65]), other.clone()])
    );

    // Apply the later snapshot to both storage histories. The guest still sees
    // the first pulse even if the first storage attempt never committed.
    let final_image = image(&[(1, 16, vec![0xc0, 0x09, 0xd7, 0x65]), other]);
    let later = &snapshots[1];
    for mut confirmed in [original, first_commit] {
        format
            .apply_track_snapshot(
                &mut confirmed,
                later.surface(),
                later.clock_hz(),
                later.impulse_positions(),
            )
            .unwrap();
        assert_eq!(confirmed, final_image);
    }
}

#[test]
fn malformed_extended_adfs_are_rejected_before_track_preparation() {
    let mut padded = vec![0; FORMATTED_DISK_BYTES];
    padded[..8].copy_from_slice(b"UAE--ADF");
    assert!(validate_adf(&padded)
        .unwrap_err()
        .contains("older UAE--ADF"));

    let valid = image(&[(1, 8, vec![0x18, 0x71])]);
    for (bad, reason) in malformed_images(&valid) {
        assert!(validate_adf(&bad).unwrap_err().contains(reason), "{reason}");
        assert!(prepare_adf(&bad).unwrap_err().contains(reason), "{reason}");
    }
}

#[test]
fn non_byte_aligned_track_wraps_and_only_recorded_bits_change_in_the_reopened_image() {
    const COUNT: u32 = 100_806;
    let mut data: Vec<u8> = (0..12_612).map(|i| (i * 17 + 0x25) as u8).collect();
    data[0] = 0x91;
    // An unaligned custom sync, independent of AmigaDOS.
    for b in 0..16 {
        set_bit(&mut data, 253 + b, 0xd57a & (1 << (15 - b)) != 0);
    }
    data[12_600] = 0xb3; // six meaningful high bits, two low padding bits
    let other = (1, 15, vec![0x31, 0xbc, 0x44, 0x52]);
    let current = image(&[(1, COUNT, data.clone()), other]);
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(prepare_adf(&current).unwrap());
        nominal_index(&mut drive, standard);
        let turn = read_one_turn(&mut drive, COUNT, standard);
        for i in 0..COUNT {
            assert_eq!(bit(&turn, i), bit(&data, i), "raw bit {i}");
        }
        if standard == VideoStandard::Ntsc {
            continue;
        }
        drive.enable_floppy_recording_observer();
        for _ in 0..standard.color_clock_hz() / 5 - 11 {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = false);
        for t in -10..=18 {
            capture(&mut drive, |inputs| {
                inputs.write_data_high = ![-6, 2, 16].contains(&t)
            });
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let closed = drive.take_floppy_recordings();
        let format = DiskImageFormat::from_bytes(&current).expect("identify recording source");
        let recording_format =
            RecordingFormat::from_bytes(&current).expect("identify recording source");
        let snapshots = closed.clone().into_snapshots();
        let recordings = closed.map(|gate| recording_format.interpret(gate));
        assert_eq!(recordings.len(), 1);
        assert!(drive.take_floppy_recordings().is_empty());
        assert!(recordings[0].raw.is_some());
        let mut reopened = current.clone();
        // A concurrent edit outside the gate on this same track and in the next allocation.
        reopened[36 + 700] ^= 0x41;
        *reopened.last_mut().unwrap() = 0x75;
        let mut expected = reopened.clone();
        for (index, value) in [(COUNT - 2, true), (COUNT - 1, true), (0, false), (1, true)] {
            set_bit(&mut expected[36..], index as usize, value);
        }
        assert_eq!(snapshots.len(), 1);
        let snapshot = &snapshots[0];
        let apply_snapshot = |target: &mut Vec<u8>| {
            format.apply_track_snapshot(
                target,
                snapshot.surface(),
                snapshot.clock_hz(),
                snapshot.impulse_positions(),
            )
        };
        let mut wrong_family = vec![0xe7; FORMATTED_DISK_BYTES];
        assert!(apply_snapshot(&mut wrong_family)
            .unwrap_err()
            .contains("format changed"));
        assert_eq!(wrong_family, vec![0xe7; FORMATTED_DISK_BYTES]);
        assert!(recordings[0]
            .apply_to(&mut wrong_family)
            .unwrap_err()
            .contains("format changed"));
        assert_eq!(wrong_family, vec![0xe7; FORMATTED_DISK_BYTES]);
        let mut wrong_geometry = reopened.clone();
        wrong_geometry[20..24].copy_from_slice(&(COUNT - 2).to_be_bytes());
        let before = wrong_geometry.clone();
        assert!(apply_snapshot(&mut wrong_geometry)
            .unwrap_err()
            .contains("raw track length changed"));
        assert_eq!(wrong_geometry, before);
        assert!(recordings[0]
            .apply_to(&mut wrong_geometry)
            .unwrap_err()
            .contains("raw track length changed"));
        assert_eq!(wrong_geometry, before);

        let mut complete = current.clone();
        *complete.last_mut().unwrap() = 0x75;
        assert!(apply_snapshot(&mut complete).unwrap());
        assert!(!apply_snapshot(&mut complete).unwrap());
        let mut expected_complete = expected.clone();
        expected_complete[36 + 700] = current[36 + 700];
        assert_eq!(complete, expected_complete);
        recordings[0].apply_to(&mut reopened).unwrap();
        assert_eq!(reopened, expected);
        let mut installed = ScheduledFloppy::new(standard);
        installed
            .drive_mut(0)
            .insert_disk(prepare_adf(&complete).unwrap());
        nominal_index(&mut installed, standard);
        let actual = read_one_turn(&mut installed, COUNT, standard);
        for i in 0..COUNT {
            assert_eq!(bit(&actual, i), bit(&expected_complete[36..], i));
        }
        // Keep the old merge's independent cold-reopen observation.
        installed
            .drive_mut(0)
            .insert_disk(prepare_adf(&reopened).unwrap());
        nominal_index(&mut installed, standard);
        let actual = read_one_turn(&mut installed, COUNT, standard);
        for i in 0..COUNT {
            assert_eq!(bit(&actual, i), bit(&expected[36..], i));
        }
    }
    // A second pulse two CCK before an untouched one cannot be represented.
    let mut drive = ScheduledFloppy::default();
    drive
        .drive_mut(0)
        .insert_disk(prepare_adf(&current).unwrap());
    nominal_index(&mut drive, VideoStandard::Pal);
    drive.enable_floppy_recording_observer();
    for _ in 0..5 {
        drive.step_cck();
    }
    capture(&mut drive, |inputs| {
        inputs.write_enable_high = false;
        inputs.write_data_high = false;
    });
    drive.step_cck(); // angle 6, original bit zero still has its pulse at angle 8
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
    let closed = drive.take_floppy_recordings();
    let format = DiskImageFormat::from_bytes(&current).expect("identify recording source");
    let recording_format =
        RecordingFormat::from_bytes(&current).expect("identify recording source");
    let snapshots = closed.clone().into_snapshots();
    let recordings = closed.map(|gate| recording_format.interpret(gate));
    assert_eq!(recordings.len(), 1);
    assert_eq!(snapshots.len(), 1);
    let mut preserved = current.clone();
    for _ in 0..2 {
        let snapshot = &snapshots[0];
        assert!(format
            .apply_track_snapshot(
                &mut preserved,
                snapshot.surface(),
                snapshot.clock_hz(),
                snapshot.impulse_positions(),
            )
            .unwrap_err()
            .contains("track 0, bit 0"));
        assert_eq!(preserved, current);
        assert!(recordings[0]
            .apply_to(&mut preserved)
            .unwrap_err()
            .contains("track 0, bit 0"));
        assert_eq!(preserved, current);
    }
}

#[test]
fn recording_a_normal_entry_grows_it_and_preserves_the_other_165_descriptors_and_allocations() {
    let mut entries = vec![(1, 0, vec![0x2a, 0xc5]); 166];
    entries[0] = (0, 0, vec![0x22; 11 * 512]);
    entries[1] = (1, 21, vec![0x4b, 0x35, 0xd6, 0xa4]);
    entries[2] = (0, 45_056, vec![0x86; 11 * 512]);
    entries[164] = (1, 16, vec![0xa5, 0xc3]);
    let original = image(&entries);
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepare_adf(&original).unwrap());
    nominal_index(&mut drive, standard);
    let source = read_one_turn(&mut drive, 100_000, standard);
    assert_eq!(
        decode_amiga_sector(&source[..1088]).unwrap(),
        (0, 0, [0x22; 512])
    );
    drive.enable_floppy_recording_observer();
    // Force bits 0..3 to 0011. Their magnetic boundary is the next index fraction.
    let mut expected_raw = source.clone();
    for (i, value) in [false, false, true, true].into_iter().enumerate() {
        set_bit(&mut expected_raw, i, value);
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = false);
    for t in 1..=31 {
        capture(&mut drive, |inputs| {
            inputs.write_data_high = ![22, 29].contains(&t)
        });
        drive.step_cck();
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
    let closed = drive.take_floppy_recordings();
    let format = DiskImageFormat::from_bytes(&original).expect("identify recording source");
    let recording_format =
        RecordingFormat::from_bytes(&original).expect("identify recording source");
    let snapshots = closed.clone().into_snapshots();
    let changes = closed.map(|gate| recording_format.interpret(gate));
    assert_eq!(changes.len(), 1);
    assert_eq!(snapshots.len(), 1);
    let snapshot = &snapshots[0];
    let apply_snapshot = |target: &mut Vec<u8>| {
        format.apply_track_snapshot(
            target,
            snapshot.surface(),
            snapshot.clock_hz(),
            snapshot.impulse_positions(),
        )
    };
    // Descriptor 165 is beyond the drive's two heads. It still participates
    // in validating the whole replacement and the whole publication target.
    let mut bad = original.clone();
    bad[12 + 165 * 12 + 3] = 2;
    let before = bad.clone();
    for failure in [
        validate_adf(&bad).unwrap_err(),
        prepare_adf(&bad).unwrap_err(),
        changes[0].apply_to(&mut bad).unwrap_err(),
        apply_snapshot(&mut bad).unwrap_err(),
    ] {
        assert!(failure.contains("unsupported track type"));
    }
    assert_eq!(bad, before);

    let mut current = original.clone();
    changes[0].apply_to(&mut current).unwrap();
    entries[0] = (1, 100_000, expected_raw);
    assert_eq!(current, image(&entries));
    let mut complete = original.clone();
    apply_snapshot(&mut complete).unwrap();
    assert_eq!(complete, image(&entries));
    // On the other side the second allocation still delivers all 21 actual bits.
    capture(&mut drive, |inputs| inputs.control = 0x73);
    for _ in 0..500 {
        drive.step_cck();
    }
    next_index(&mut drive, standard);
    let side = read_one_turn(&mut drive, 21, standard);
    for i in 0..21 {
        assert_eq!(bit(&side, i), bit(&entries[1].2, i));
    }
}

#[test]
fn the_same_magnetic_gap_erasure_publishes_only_to_the_extended_image() {
    let ordinary = vec![0; FORMATTED_DISK_BYTES];
    let packed = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    let mut extended = image(&[(1, 100_000, packed.to_vec())]);
    let standard = VideoStandard::Pal;
    let hz = u64::from(standard.color_clock_hz());
    let mut controllers = [&ordinary, &extended].map(|bytes| {
        let mut drive = ScheduledFloppy::new(standard);
        drive.drive_mut(0).insert_disk(prepare_adf(bytes).unwrap());
        drive.enable_floppy_recording_observer();
        nominal_index(&mut drive, standard);
        drive
    });

    // The first cell of byte 12,300 is in the gap after all eleven sectors.
    // 0xAA starts with a pulse, which the gate erases at its trailing edge.
    let cell = 98_400;
    assert_eq!(packed[12_300], 0xaa);
    let tick = ((cell + 1) * hz).div_ceil(500_000);
    for drive in &mut controllers {
        for _ in 1..tick {
            drive.step_cck();
        }
        capture(drive, |pins| pins.write_enable_high = false);
        drive.step_cck();
        capture(drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
    }
    let ordinary_changes =
        take_changes(&mut controllers[0], &ordinary).expect("identify ordinary recording source");
    let extended_changes =
        take_changes(&mut controllers[1], &extended).expect("identify extended recording source");
    assert_eq!(ordinary_changes.len(), 1);
    assert!(ordinary_changes[0].is_empty());
    assert_eq!(extended_changes.len(), 1);
    assert!(extended_changes[0].raw.is_some());
    let mut ordinary_output = ordinary.clone();
    ordinary_changes[0].apply_to(&mut ordinary_output).unwrap();
    assert_eq!(ordinary_output, ordinary);
    let mut expected = extended.clone();
    expected[24 + 12_300] = 0x2a;
    extended_changes[0].apply_to(&mut extended).unwrap();
    assert_eq!(extended, expected);
    let [ordinary_drive, extended_drive] = &mut controllers;
    next_index(ordinary_drive, standard);
    next_index(extended_drive, standard);
    for _ in 0..hz / 5 {
        ordinary_drive.step_cck();
        extended_drive.step_cck();
        assert_eq!(ordinary_drive.pins, extended_drive.pins);
    }
}

#[test]
fn recording_on_an_omitted_surface_requires_its_descriptor_before_publication() {
    const NOMINAL_CELLS: u32 = 100_000;
    const PULSE_CELL: u64 = 10;

    let first = (1, 13, vec![0xa6, 0xcb, 0x17, 0x39]);
    let original = image(&[first.clone()]);
    let format = RecordingFormat::from_bytes(&original).unwrap();
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepare_adf(&original).unwrap());
    drive.enable_floppy_recording_observer();
    nominal_index(&mut drive, standard);
    capture(&mut drive, |pins| pins.control = 0x73);
    next_index(&mut drive, standard);
    assert_eq!(drive.drive(0).side, 1);
    assert_eq!(
        read_one_turn(&mut drive, NOMINAL_CELLS, standard),
        vec![0; 12_500]
    );

    // The eleventh nominal cell ends at the first CCK at or beyond 11/100,000
    // of a revolution from INDEX. First visit it without a pulse, then write one.
    let lap = u64::from(standard.color_clock_hz() / 5);
    let write_tick = ((PULSE_CELL + 1) * lap).div_ceil(u64::from(NOMINAL_CELLS));
    for pulse in [false, true] {
        for _ in 1..write_tick {
            drive.step_cck();
        }
        capture(&mut drive, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = !pulse;
        });
        drive.step_cck();
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        next_index(&mut drive, standard);
    }

    let changes = drive.take_floppy_recordings().map(|gate| {
        assert_eq!((gate.drive(), gate.surface()), (0, 1));
        assert_eq!((gate.first_tick(), gate.count()), (write_tick as u32, 1));
        (gate.sample(0), format.interpret(gate))
    });
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].0, (false, false));
    assert!(changes[0].1.is_empty());
    let mut current = original.clone();
    changes[0].1.apply_to(&mut current).unwrap();
    assert_eq!(current, original);

    let (sample, recording) = &changes[1];
    assert_eq!(*sample, (false, true));
    assert!(recording.sectors.is_empty());
    assert!(recording.raw.is_some());
    assert_eq!(
        recording.apply_to(&mut current).unwrap_err(),
        "The current UAE-1ADF has no descriptor for the recorded surface"
    );
    assert_eq!(current, original);
    let mut expected_raw = vec![0; 12_500];
    expected_raw[1] = 0x20; // Cell 10 is the third bit of byte 1.
    assert_eq!(
        read_one_turn(&mut drive, NOMINAL_CELLS, standard),
        expected_raw
    );

    let mut added = vec![0; 12_500];
    let padding = [0x51, 0x84, 0xef, 0x27];
    added.extend(padding);
    let mut repaired = image(&[first.clone(), (1, NOMINAL_CELLS, added)]);
    expected_raw.extend(padding);
    recording.apply_to(&mut repaired).unwrap();
    assert_eq!(repaired, image(&[first, (1, NOMINAL_CELLS, expected_raw)]));
}
