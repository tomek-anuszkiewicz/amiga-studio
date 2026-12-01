mod common;
use common::capture;

use config::VideoStandard;
use floppy::{decode_amiga_sector, validate_adf, ScheduledFloppy, FORMATTED_DISK_BYTES};

type Entry = (u8, u32, Vec<u8>);

fn image(entries: &[Entry]) -> Vec<u8> {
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

fn nominal_index(controller: &mut ScheduledFloppy, standard: VideoStandard) {
    capture(controller, |inputs| inputs.control = 0x7f);
    controller.step_cck();
    capture(controller, |inputs| inputs.control = 0x77);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        controller.step_cck();
    }
    assert!(controller.drive(0).is_ready());
    next_index(controller, standard);
}

fn next_index(controller: &mut ScheduledFloppy, standard: VideoStandard) {
    assert!((0..=standard.color_clock_hz() / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    }));
}

fn set_bit(bytes: &mut [u8], index: usize, value: bool) {
    let mask = 0x80 >> (index % 8);
    if value {
        bytes[index / 8] |= mask;
    } else {
        bytes[index / 8] &= !mask;
    }
}

fn bit(bytes: &[u8], index: u32) -> bool {
    bytes[(index / 8) as usize] & (0x80 >> (index % 8)) != 0
}

#[test]
fn startup_storage_reuses_full_turn_recordings_at_the_raw_density_limit() {
    const COUNT: u32 = 160_000;
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut drive = ScheduledFloppy::new(standard);
        drive.enable_floppy_recording_observer();
        let mut current = image(&[(1, COUNT, vec![0xff; 20_000])]);
        assert!(drive.drive_mut(0).insert_disk(&current));
        nominal_index(&mut drive, standard);
        let startup = drive.recording_storage().unwrap();
        let lap = standard.color_clock_hz() / 5;
        let mut expected = vec![0; 20_000];

        // First erase the whole turn. On the next turn record a pulse at bit 7's boundary.
        capture(&mut drive, |inputs| inputs.write_enable_high = false);
        for clock in (0..lap).step_by(72_000) {
            // Collection during the full turn leaves the current gate open.
            assert!(drive.take_floppy_recordings().is_empty());
            let remaining = lap - clock;
            for _ in 0..remaining.min(72_000) {
                drive.step_cck();
            }
        }
        let pulse_tick = (8 * lap).div_ceil(COUNT);
        for tick in 1..=pulse_tick {
            capture(&mut drive, |inputs| {
                inputs.write_data_high = tick != pulse_tick
            });
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let closed = drive.recording_storage().unwrap();
        assert_eq!(closed.gates, 1);
        assert_eq!(closed.sample_bytes, lap.div_ceil(4) as usize);
        assert_eq!(
            (closed.gate_capacity, closed.sample_capacity),
            (startup.gate_capacity, startup.sample_capacity)
        );
        let recordings = drive.take_floppy_recordings();
        assert_eq!(recordings.len(), 1);
        set_bit(&mut expected, 7, true);
        recordings[0].apply_to(&mut current).unwrap();
        assert_eq!(current, image(&[(1, COUNT, expected)]));
        assert!(drive.take_floppy_recordings().is_empty());

        // Reuse the same observation slot and begin with an erasure in its first byte.
        // The previous gate's packed samples must not affect this write.
        next_index(&mut drive, standard);
        capture(&mut drive, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = true;
        });
        for _ in 0..pulse_tick {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let recordings = drive.take_floppy_recordings();
        assert_eq!(recordings.len(), 1);
        recordings[0].apply_to(&mut current).unwrap();
        assert_eq!(current, image(&[(1, COUNT, vec![0; 20_000])]));
        assert!(drive.take_floppy_recordings().is_empty());
    }
}

#[test]
fn simultaneous_head_changes_and_reset_report_both_closures_for_all_drives_in_order() {
    const COUNT: u32 = 160_000;
    let empty = (1, COUNT, vec![0; 20_000]);
    let original = image(&[empty.clone(), empty.clone()]);
    let standard = VideoStandard::Pal;
    let mut drives = ScheduledFloppy::new(standard);
    drives.enable_floppy_recording_observer();
    drives.set_connections([true; 4]).unwrap();
    for index in 0..config::FLOPPY_DRIVE_COUNT {
        assert!(drives.drive_mut(index).insert_disk(&original));
    }
    for _ in 0..2 {
        capture(&mut drives, |inputs| inputs.control = 0x7f);
        drives.step_cck();
        capture(&mut drives, |inputs| inputs.control = 0x07);
        for _ in 0..standard.color_clock_hz().div_ceil(2) {
            drives.step_cck();
        }
        assert!(drives.drives().iter().all(|drive| drive.is_ready()));
        next_index(&mut drives, standard);
        capture(&mut drives, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = false;
        });
        drives.step_cck();
        assert!(drives.take_floppy_recordings().is_empty());
        capture(&mut drives, |inputs| inputs.write_enable_high = true);
        drives.step_cck();

        // Read the new transition on its next revolution before collecting any gates.
        next_index(&mut drives, standard);
        drives.step_cck();
        assert!(!drives.pins.read_data_high);
        next_index(&mut drives, standard);
        capture(&mut drives, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = true;
        });
        drives.step_cck();

        // The latest sampled values now erase the old pulses. Taking closed
        // gates on a copy must both recover those pulses and leave the erasures open.
        let mut in_progress = drives.clone();
        let earlier = in_progress.take_floppy_recordings();
        assert_eq!(earlier.len(), 4);
        let mut restored = empty.clone();
        set_bit(&mut restored.2, COUNT as usize - 1, true);
        let first = image(&[restored, empty.clone()]);
        for (drive, record) in earlier.iter().enumerate() {
            assert_eq!(record.drive, drive);
            let mut file = original.clone();
            record.apply_to(&mut file).unwrap();
            assert_eq!(file, first);
        }
        in_progress.finish_floppy_recordings();
        let erasures = in_progress.take_floppy_recordings();
        assert_eq!(erasures.len(), 4);
        for (drive, record) in erasures.iter().enumerate() {
            assert_eq!(record.drive, drive);
            let mut file = first.clone();
            record.apply_to(&mut file).unwrap();
            assert_eq!(file, original);
        }

        // The side change closes four erasures and reset closes four new writes.
        let before = drives.recording_storage().unwrap();
        capture(&mut drives, |inputs| {
            inputs.control = 0x03;
            inputs.write_data_high = false;
        });
        drives.step_cck();
        drives.reset();
        let closed = drives.recording_storage().unwrap();
        assert_eq!(closed.gates, before.gates + 8);
        assert_eq!(closed.sample_bytes, before.sample_bytes + 8);
        assert_eq!(
            (closed.gate_capacity, closed.sample_capacity),
            (before.gate_capacity, before.sample_capacity)
        );
        // Ejection removes the source tracks before the pending results are requested.
        // Another drive immediately acquires unrelated media with a different bit grid.
        drives.drive_mut(0).eject_disk();
        assert!(drives
            .drive_mut(1)
            .insert_disk(&image(&[(1, 16, vec![0xa4, 0x55])])));
        let recordings = drives.take_floppy_recordings();
        assert_eq!(recordings.len(), 12);
        let mut changed = empty.clone();
        set_bit(&mut changed.2, COUNT as usize - 1, true);
        let mut files = [(); 4].map(|_| original.clone());
        for (index, recording) in recordings.iter().enumerate() {
            assert_eq!(recording.drive, index % 4);
            let file = &mut files[recording.drive];
            recording.apply_to(file).unwrap();
            let expected = match index / 4 {
                0 => image(&[changed.clone(), empty.clone()]),
                1 => original.clone(),
                _ => image(&[empty.clone(), changed.clone()]),
            };
            assert_eq!(*file, expected);
        }
        assert!(drives.take_floppy_recordings().is_empty());
        for index in 0..4 {
            assert!(drives.drive_mut(index).insert_disk(&original));
        }
    }
}

// The trailing edge of bit i occurs at (i + 1) / count revolutions.
// The oracle advances through those edges independently of the drive's clock integrator.
fn read_one_turn(controller: &mut ScheduledFloppy, count: u32, standard: VideoStandard) -> Vec<u8> {
    let lap = u64::from(standard.color_clock_hz() / 5);
    let mut next_bit = 0;
    let mut bytes = vec![0; count.div_ceil(8) as usize];
    for tick in 1..=lap {
        controller.step_cck();
        if tick == (u64::from(next_bit + 1) * lap).div_ceil(u64::from(count)) {
            set_bit(
                &mut bytes,
                next_bit as usize,
                !controller.pins.read_data_high,
            );
            next_bit += 1;
        } else {
            assert!(
                controller.pins.read_data_high,
                "unexpected transition at tick {tick}"
            );
        }
    }
    assert_eq!(next_bit, count);
    bytes
}

#[test]
fn an_old_signature_cannot_mount_as_an_ordinary_disk() {
    let mut padded = vec![0; FORMATTED_DISK_BYTES];
    padded[..8].copy_from_slice(b"UAE--ADF");
    let mut drives = ScheduledFloppy::default();
    assert!(!drives.drive_mut(0).insert_disk(&padded));
    assert!(!drives.drive(0).disk_inserted);
    assert!(validate_adf(&padded)
        .unwrap_err()
        .contains("older UAE--ADF"));

    let valid = image(&[(1, 8, vec![0x18, 0x71])]);
    let mut drive = ScheduledFloppy::default();
    assert!(drive.drive_mut(0).insert_disk(&valid));
    let original = drive.clone();
    let mut malformed = vec![
        (b"UAE-1ADF".to_vec(), "header"),
        (valid[..20].to_vec(), "descriptor table"),
        (valid[..25].to_vec(), "truncated track allocation"),
        (image(&[(1, 17, vec![0; 2])]), "used bit count"),
        (image(&[(0, 0, vec![0; 4])]), "eleven"),
        (image(&[(1, 8, vec![0; 3])]), "odd track allocation"),
        (image(&[(2, 8, vec![0; 2])]), "unsupported track type"),
        (image(&[(1, 190_000, vec![0; 24_000])]), "density"),
    ];
    let mut multirevolution = valid.clone();
    multirevolution[14] = 1;
    malformed.push((multirevolution, "multiple revolutions"));
    let mut padded = valid.clone();
    padded.resize(FORMATTED_DISK_BYTES, 0);
    malformed.push((padded, "Unexpected data"));
    for (bad, reason) in malformed {
        assert!(validate_adf(&bad).unwrap_err().contains(reason), "{reason}");
        assert!(!drive.drive_mut(0).insert_disk(&bad));
        assert!(drive.drive(0) == original.drive(0));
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
        assert!(drive.drive_mut(0).insert_disk(&current));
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
        let recordings = drive.take_floppy_recordings();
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
        recordings[0].apply_to(&mut reopened).unwrap();
        assert_eq!(reopened, expected);
        let mut installed = ScheduledFloppy::new(standard);
        assert!(installed.drive_mut(0).insert_disk(&reopened));
        nominal_index(&mut installed, standard);
        let actual = read_one_turn(&mut installed, COUNT, standard);
        for i in 0..COUNT {
            assert_eq!(bit(&actual, i), bit(&expected[36..], i));
        }
    }
    // A second pulse two CCK before an untouched one cannot be represented.
    let mut drive = ScheduledFloppy::default();
    assert!(drive.drive_mut(0).insert_disk(&current));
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
    let recordings = drive.take_floppy_recordings();
    assert_eq!(recordings.len(), 1);
    let mut preserved = current.clone();
    for _ in 0..2 {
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
    assert!(drive.drive_mut(0).insert_disk(&original));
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
    let changes = drive.take_floppy_recordings();
    assert_eq!(changes.len(), 1);
    let mut current = original.clone();
    changes[0].apply_to(&mut current).unwrap();
    entries[0] = (1, 100_000, expected_raw);
    assert_eq!(current, image(&entries));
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
fn read_pulse_and_track_zero_arrive_together_in_either_drive_order() {
    let standard = VideoStandard::Pal;
    let turn = standard.color_clock_hz() / 5;
    // Bit 63 of 128 crosses the reading head exactly halfway through the turn.
    let mut data = vec![0; 16];
    data[7] = 1;
    let blank = (1, 128, vec![0; 16]);
    let reader = image(&[blank.clone(), blank.clone(), (1, 128, data)]);
    let seek = image(&[blank.clone(), blank.clone(), blank]);
    for reading_drive in [0, 1] {
        let moving_drive = 1 - reading_drive;
        let mut drives = ScheduledFloppy::new(standard);
        drives.set_connections([true, true, false, false]).unwrap();
        assert!(drives.drive_mut(reading_drive).insert_disk(&reader));
        assert!(drives.drive_mut(moving_drive).insert_disk(&seek));
        for index in 0..2 {
            drives.drive_mut(index).cylinder = 1;
        }
        capture(&mut drives, |inputs| inputs.control = 0x7f);
        drives.step_cck();
        capture(&mut drives, |inputs| inputs.control = 0x67);
        for _ in 0..standard.color_clock_hz().div_ceil(2) {
            drives.step_cck();
        }
        next_index(&mut drives, standard);
        drives.take_activity();
        let edge = turn.div_ceil(2);
        let first_travel = edge - 10_641 + 1;
        let only_seeker = 0x7f & !(0x08 << moving_drive);
        for tick in 1..=edge + 1 {
            if tick == first_travel - 10 {
                capture(&mut drives, |inputs| inputs.control = only_seeker & !1);
            }
            if tick == first_travel {
                capture(&mut drives, |inputs| inputs.control = only_seeker);
            }
            if tick == first_travel + 1 {
                capture(&mut drives, |inputs| inputs.control = 0x67);
            }
            drives.step_cck();
            assert_eq!(
                drives.take_activity(),
                std::array::from_fn(|drive| (drive == moving_drive && tick == first_travel)
                    || (drive == reading_drive && tick == edge)),
                "drive activity at {tick}"
            );
            let sense = drives.sample_ciaa_port_a_inputs();
            assert_eq!(sense & 0x10 == 0, tick >= edge, "TRACK0 at {tick}");
            assert_eq!(
                !drives.pins.read_data_high,
                tick == edge,
                "READ DATA at {tick}"
            );
        }
        assert_eq!(drives.drive(reading_drive).cylinder, 1);
        assert_eq!(drives.drive(moving_drive).cylinder, 0);
    }
}

fn four_recording_drives(standard: VideoStandard, files: &[Vec<u8>; 4]) -> ScheduledFloppy {
    let mut drives = ScheduledFloppy::new(standard);
    assert!(drives.set_connections([true; 4]).is_ok());
    drives.enable_floppy_recording_observer();
    for (index, file) in files.iter().enumerate() {
        assert!(drives.drive_mut(index).insert_disk(file));
    }
    capture(&mut drives, |pins| pins.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |pins| pins.control = 0x07);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        drives.step_cck();
    }
    next_index(&mut drives, standard);
    drives
}

#[test]
fn four_carried_turns_and_a_full_playback_interval_fit_and_keep_their_contents_on_adoption() {
    const BITS: u32 = 128;
    const INTERVAL_CCKS: u32 = 96_000;
    let standard = VideoStandard::Ntsc;
    let lap = standard.color_clock_hz() / 5;
    let mut files: [_; 4] =
        std::array::from_fn(|index| image(&[(1, BITS, vec![0x11 << index; 16])]));
    let mut drives = four_recording_drives(standard, &files);
    let initial = drives.recording_storage().unwrap();
    assert_eq!(initial.gate_capacity, 4 * (1 + INTERVAL_CCKS as usize));
    assert_eq!(
        initial.sample_capacity,
        4 * (lap.div_ceil(4) + INTERVAL_CCKS) as usize
    );

    capture(&mut drives, |pins| pins.write_enable_high = false);
    for _ in 0..lap {
        drives.step_cck();
    }
    assert!(drives.take_floppy_recordings().is_empty());
    // The full turns were still open at collection. Close them on the first
    // clock of the new interval and record a pulse at the next bit boundary.
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    let pulse_tick = lap.div_ceil(BITS);
    for tick in 2..INTERVAL_CCKS {
        capture(&mut drives, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = tick != pulse_tick;
        });
        drives.step_cck();
    }
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    let closed = drives.recording_storage().unwrap();
    assert_eq!(closed.gates, 8);
    assert_eq!(
        closed.sample_bytes,
        4 * (lap.div_ceil(4) + (INTERVAL_CCKS - 2).div_ceil(4)) as usize
    );
    assert_eq!(
        (closed.gate_capacity, closed.sample_capacity),
        (initial.gate_capacity, initial.sample_capacity)
    );
    assert_eq!(drives.clone().recording_storage(), Some(closed));

    // The written transition is readable before either gate is collected.
    next_index(&mut drives, standard);
    for _ in 0..pulse_tick {
        drives.step_cck();
    }
    assert!(!drives.pins.read_data_high);

    drives.enable_floppy_recording_observer();
    assert_eq!(drives.recording_storage(), Some(initial));
    // Erase that pulse on the next turn. Its result must follow the eight
    // gates that were already complete when the playback owner adopted them.
    next_index(&mut drives, standard);
    capture(&mut drives, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = true;
    });
    for _ in 0..pulse_tick {
        drives.step_cck();
    }
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    let reused = drives.recording_storage().unwrap();
    assert_eq!(reused.gates, 4);
    assert_eq!(reused.sample_bytes, 4 * pulse_tick.div_ceil(4) as usize);
    assert_eq!(
        (reused.gate_capacity, reused.sample_capacity),
        (initial.gate_capacity, initial.sample_capacity)
    );
    let recordings = drives.take_floppy_recordings();
    assert_eq!(recordings.len(), 12);
    for (entry, recording) in recordings.iter().enumerate() {
        assert_eq!(recording.drive, entry % 4);
        recording.apply_to(&mut files[entry % 4]).unwrap();
        let mut expected = vec![0; 16];
        if (4..8).contains(&entry) {
            expected[0] = 0x80;
        }
        assert_eq!(files[entry % 4], image(&[(1, BITS, expected)]));
    }
    assert!(drives.take_floppy_recordings().is_empty());
    assert_eq!(drives.recording_storage(), Some(initial));
}

#[test]
fn a_full_turn_that_exceeds_the_packed_byte_limit_leaves_both_queues_intact() {
    let standard = VideoStandard::Ntsc;
    let lap = standard.color_clock_hz() / 5;
    let files = std::array::from_fn(|_| image(&[(1, 128, vec![0; 16])]));
    let mut drives = four_recording_drives(standard, &files);
    capture(&mut drives, |pins| pins.write_enable_high = false);
    for _ in 0..lap {
        drives.step_cck();
    }
    drives.finish_floppy_recordings();
    for _ in 0..lap {
        drives.step_cck();
    }
    drives.finish_floppy_recording(0);
    drives.finish_floppy_recording(1);
    let before = drives.recording_storage().unwrap();
    assert_eq!(before.gates, 6);
    let packed_turn = lap.div_ceil(4) as usize;
    assert_eq!(before.sample_bytes, 6 * packed_turn);
    assert!(before.sample_capacity - before.sample_bytes < packed_turn);
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drives.finish_floppy_recording(2);
    }))
    .expect_err("the packed samples of another turn must exceed the limit");
    assert!(error
        .downcast_ref::<String>()
        .unwrap()
        .contains("Floppy recording queue overflow on DF2"));
    assert_eq!(drives.recording_storage(), Some(before));
}

#[test]
fn pulse_at_index_belongs_to_the_drive_that_emitted_it() {
    let standard = VideoStandard::Pal;
    for reader in 0..2 {
        let mut drives = ScheduledFloppy::new(standard);
        drives.set_connections([true, true, false, false]).unwrap();
        for drive in 0..2 {
            let last_bit = u8::from(drive == reader);
            assert!(drives
                .drive_mut(drive)
                .insert_disk(&image(&[(1, 16, vec![0, last_bit])])));
        }
        capture(&mut drives, |pins| pins.control = 0x7f);
        drives.step_cck();
        capture(&mut drives, |pins| pins.control = 0x67);
        for _ in 0..standard.color_clock_hz().div_ceil(2) {
            drives.step_cck();
        }
        next_index(&mut drives, standard);
        assert!(!drives.pins.read_data_high);
        assert_eq!(
            drives.take_activity(),
            std::array::from_fn(|drive| drive == reader)
        );
        for _ in 0..standard.color_clock_hz() / 5 - 1 {
            drives.step_cck();
            assert!(drives.pins.read_data_high);
        }
        assert_eq!(drives.take_activity(), [false; 4]);
        drives.step_cck();
        assert!(!drives.pins.index_high && !drives.pins.read_data_high);
        assert_eq!(
            drives.take_activity(),
            std::array::from_fn(|drive| drive == reader)
        );
    }
    let mut external = ScheduledFloppy::default();
    external.publish_disk_signals(floppy::DiskSignalSource::ExternalConnector, false, false);
    assert!(!external.pins.read_data_high && !external.pins.index_high);
    assert_eq!(external.take_activity(), [false; 4]);
}
