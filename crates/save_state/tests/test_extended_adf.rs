#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/recording.rs"]
mod recording;

use common::capture;

use config::VideoStandard;
use drive::ScheduledFloppy;
use machine_loop::floppy as drive;
use machine_loop::A500Machine;
use recording::{FloppyRecording, RecordingFormat};
use save_state::disk_image::{
    mfm::decode_amiga_sector, prepare_adf, validate_adf, DiskImageFormat, FORMATTED_DISK_BYTES,
};

use save_state::{launch::mount_with_name, MediaSources};

type Entry = (u8, u32, Vec<u8>);

fn take_changes(
    controller: &mut ScheduledFloppy,
    source: &[u8],
) -> Result<Vec<FloppyRecording>, String> {
    let format = RecordingFormat::from_bytes(source)?;
    Ok(controller
        .take_floppy_recordings()
        .map(|gate| format.interpret(gate)))
}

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
fn startup_storage_reuses_full_turn_recordings_at_the_raw_density_limit() {
    const COUNT: u32 = 160_000;
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut drive = ScheduledFloppy::new(standard);
        drive.enable_floppy_recording_observer();
        let mut current = image(&[(1, COUNT, vec![0xff; 20_000])]);
        drive
            .drive_mut(0)
            .insert_disk(prepare_adf(&current).unwrap());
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
        let recordings = take_changes(&mut drive, &current).expect("identify recording source");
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
        let recordings = take_changes(&mut drive, &current).expect("identify recording source");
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
        drives
            .drive_mut(index)
            .insert_disk(prepare_adf(&original).unwrap());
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
        let earlier = take_changes(&mut in_progress, &original).expect("identify recording source");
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
        let erasures =
            take_changes(&mut in_progress, &original).expect("identify recording source");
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
        drives
            .drive_mut(1)
            .insert_disk(prepare_adf(&image(&[(1, 16, vec![0xa4, 0x55])])).unwrap());
        let closed = drives.take_floppy_recordings();
        let format = RecordingFormat::from_bytes(&original).expect("identify recording source");
        let snapshots = closed.clone().into_snapshots();
        let recordings = closed.map(|gate| format.interpret(gate));
        assert_eq!(snapshots.len(), 12);
        assert_eq!(recordings.len(), 12);
        for (index, snapshot) in snapshots.iter().enumerate() {
            let (surface, positions): (usize, &[u32]) = match index / 4 {
                0 => (0, &[1]),
                1 => (0, &[]),
                _ => (1, &[2]),
            };
            assert_eq!(snapshot.drive(), index % 4);
            assert_eq!(snapshot.surface(), surface);
            assert_eq!(snapshot.clock_hz(), standard.color_clock_hz());
            assert_eq!(snapshot.impulse_positions(), positions);
        }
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
            drives
                .drive_mut(index)
                .insert_disk(prepare_adf(&original).unwrap());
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
    assert!(validate_adf(&padded)
        .unwrap_err()
        .contains("older UAE--ADF"));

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
    let mut multiple_revolutions = valid.clone();
    multiple_revolutions[14] = 1;
    malformed.push((multiple_revolutions, "multiple revolutions"));
    let mut padded = valid.clone();
    padded.resize(FORMATTED_DISK_BYTES, 0);
    malformed.push((padded, "Unexpected data"));
    for (bad, reason) in malformed {
        assert!(validate_adf(&bad).unwrap_err().contains(reason), "{reason}");
        assert!(prepare_adf(&bad).unwrap_err().contains(reason), "{reason}");
        let failure = mount_with_name(&mut machine, &mut sources, 0, Some(&bad), Some("bad.adf"));
        assert!(failure.unwrap_err().contains(reason), "{reason}");
        assert_eq!(machine.save_state(), original);
        let source = sources.disks[0].as_ref().unwrap();
        assert_eq!(source.name.as_deref(), Some("valid.adf"));
        assert_eq!(source.bytes, valid);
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

fn four_recording_drives(
    standard: VideoStandard,
    files: &[Vec<u8>; 4],
) -> Result<ScheduledFloppy, String> {
    let mut drives = ScheduledFloppy::new(standard);
    assert!(drives.set_connections([true; 4]).is_ok());
    drives.enable_floppy_recording_observer();
    for (index, file) in files.iter().enumerate() {
        drives.drive_mut(index).insert_disk(prepare_adf(file)?);
    }
    capture(&mut drives, |pins| pins.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |pins| pins.control = 0x07);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        drives.step_cck();
    }
    next_index(&mut drives, standard);
    Ok(drives)
}

#[test]
fn four_carried_turns_and_a_full_playback_interval_fit_and_keep_their_contents_on_adoption() {
    const BITS: u32 = 128;
    const INTERVAL_CCKS: u32 = 96_000;
    let standard = VideoStandard::Ntsc;
    let lap = standard.color_clock_hz() / 5;
    let mut files: [_; 4] =
        std::array::from_fn(|index| image(&[(1, BITS, vec![0x11 << index; 16])]));
    let mut drives =
        four_recording_drives(standard, &files).expect("prepare four recording drives");
    let formats = files
        .each_ref()
        .map(|file| RecordingFormat::from_bytes(file).unwrap());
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
    let recordings = drives
        .take_floppy_recordings()
        .map(|gate| formats[gate.drive()].interpret(gate));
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
