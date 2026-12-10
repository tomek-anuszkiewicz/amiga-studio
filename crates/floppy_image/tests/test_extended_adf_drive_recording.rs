//! Extended ADF recording capacity and gate closure across drive transitions.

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
use extended_adf::image;
use floppy as drive;
use floppy::ScheduledFloppy;
use floppy_image::prepare_adf;
use recording::RecordingFormat;
use track_recording::{next_index, nominal_index, set_bit, take_changes};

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
