mod common;
use common::{capture, disk_with_tracks, nominal_disk, pal_sector_disk, spin_to_index};
#[path = "support/magnetic_storage.rs"]
mod magnetic_storage;

use config::floppy_geometry::UniformTrackGrid;
use config::VideoStandard;
use drive::{ScheduledFloppy, Track, TrackTiming};
use floppy as drive;
use magnetic_storage::magnetic_storage_bytes;

#[test]
fn electronic_reset_retains_mounted_media_and_head_position() {
    let mut controller = ScheduledFloppy::new(config::VideoStandard::Pal);
    controller
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
    controller
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
fn deselection_and_side_changes_keep_spindle_phase_and_eject_releases_output() {
    let mut reference = ScheduledFloppy::new(config::VideoStandard::Pal);
    reference
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
    for _ in 0..3_500 {
        switched.step_cck();
        reference.step_cck();
    }
    switched
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
    assert!(switched.drive(0).is_ready());
    assert!(
        switched.drive(0) == reference.drive(0),
        "reinsertion changed the speed or angular position"
    );
}

#[test]
fn a_write_pulse_before_angular_advance_is_preserved() {
    let mut drive = ScheduledFloppy::default();
    let clock = config::VideoStandard::Pal.color_clock_hz();
    let blank = Track::from_grid_cells(clock, vec![0; 12_668]).unwrap();
    let disk = disk_with_tracks([blank]).unwrap();
    drive.drive_mut(0).insert_disk(disk.clone());
    assert!(drive.recording_storage().is_none());
    drive.set_connections([true, true, false, false]).unwrap();
    drive.drive_mut(1).insert_disk(disk);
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
    for index in 0..2 {
        original
            .drive_mut(index)
            .insert_disk(pal_sector_disk().expect("assemble PAL sector test disk"));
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
    empty
        .drive_mut(0)
        .insert_disk(pal_sector_disk().expect("assemble PAL sector test disk"));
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
fn side_and_write_recovery_delay_only_the_read_signal() {
    let standard = config::VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(pal_sector_disk().expect("assemble PAL sector test disk"));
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

#[test]
fn prepared_tracks_reject_incomplete_or_excess_dimensions() {
    let clock = VideoStandard::Pal.color_clock_hz();
    assert!(Track::from_grid_cells(clock, vec![0; 12_667]).is_err());
    assert!(Track::from_grid_cells(clock, vec![0; 12_669]).is_err());
    assert!(Track::from_packed_revolution(0, vec![]).is_err());
    assert!(Track::from_packed_revolution(9, vec![0]).is_err());
    assert!(Track::from_packed_revolution(8, vec![0; 2]).is_err());
    let track = Track::from_grid_cells(clock, vec![0; 12_668]).unwrap();
    assert!(floppy::FloppyDisk::from_tracks(vec![track.clone(); 159]).is_err());
    assert!(floppy::FloppyDisk::from_tracks(vec![track; 161]).is_err());
}

fn marked_data(count: u32, marks: &[u32]) -> Vec<u8> {
    let mut packed = vec![0; count.div_ceil(8) as usize];
    for &bit in marks {
        packed[(bit / 8) as usize] |= 0x80 >> (bit % 8);
    }
    packed
}

#[test]
fn raw_read_uses_declared_boundaries_and_ignores_padding_on_both_clocks() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let turn = hz / 5;
        let local = UniformTrackGrid::new(hz).bit_count();
        for count in [99_995, 100_807, 102_807, local] {
            let marks = [0, 3, 10, 89, count / 2, count - 2, count - 1];
            let mut packed = marked_data(count, &marks);
            if count % 8 != 0 {
                *packed.last_mut().unwrap() |= 0xff >> (count % 8);
            }
            let raw = Track::from_packed_revolution(count, packed.clone()).unwrap();
            assert_eq!(raw.timing(), TrackTiming::Uniform);
            assert_eq!(magnetic_storage_bytes(&raw), Some((packed.len(), 0)));
            let mut drive = ScheduledFloppy::new(standard);
            drive
                .drive_mut(0)
                .insert_disk(disk_with_tracks([raw]).unwrap());
            spin_to_index(&mut drive, standard);
            let mut expected = marks.map(|bit| {
                ((u64::from(bit + 1) * u64::from(turn)).div_ceil(u64::from(count)) as u32) % turn
            });
            expected.sort_unstable();
            for _ in 0..2 {
                let mut read = Vec::new();
                for tick in 0..turn {
                    if !drive.pins.read_data_high {
                        read.push(tick);
                    }
                    assert_eq!(!drive.pins.index_high, tick < turn.div_ceil(50));
                    drive.step_cck();
                }
                assert_eq!(read, expected, "{standard:?} with {count} raw bits");
            }
            let tracks = drive.tracks(0).as_ref().unwrap();
            assert_eq!(tracks[0].packed_cells(), Some((count, packed.as_slice())));
            assert_eq!(magnetic_storage_bytes(&tracks[0]), Some((packed.len(), 0)));
            assert_eq!(magnetic_storage_bytes(&tracks[1]), Some((0, 0)));
        }
    }
}

#[test]
fn first_accepted_erase_trims_or_pads_raw_prefix_and_equal_write_uses_new_geometry() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let turn = hz / 5;
        let count = UniformTrackGrid::new(hz).bit_count();
        let first_crossing = turn.div_ceil(count);
        for (raw_count, last_bit) in [
            (99_995, true),
            (99_994, false),
            (99_994, true),
            (102_807, true),
            (count, true),
        ] {
            // The first set bit is erased, and the second one is written with
            // the same value after normalization. Extra marks locate the trim.
            let prefix_last = raw_count.min(count) - 1;
            let mut source = vec![false; raw_count as usize];
            for bit in [0, 1, 21, raw_count - 1, prefix_last - 1] {
                source[bit as usize] = true;
            }
            source[prefix_last as usize] = last_bit;
            let marks: Vec<_> = (0..raw_count).filter(|&bit| source[bit as usize]).collect();
            let raw =
                Track::from_packed_revolution(raw_count, marked_data(raw_count, &marks)).unwrap();
            let mut drive = ScheduledFloppy::new(standard);
            drive
                .drive_mut(0)
                .insert_disk(disk_with_tracks([raw.clone()]).unwrap());
            spin_to_index(&mut drive, standard);
            drive.enable_floppy_recording_observer();

            let mut protected = drive.clone();
            protected.drive_mut(0).write_protected = true;
            capture(&mut protected, |pins| pins.write_enable_high = false);
            for _ in 0..first_crossing {
                protected.step_cck();
            }
            assert_eq!(protected.tracks(0).as_ref().unwrap()[0], raw);
            assert!(protected.take_floppy_recordings().is_empty());

            for _ in 1..first_crossing {
                drive.step_cck();
            }
            capture(&mut drive, |pins| {
                pins.write_enable_high = false;
                pins.write_data_high = true;
            });
            drive.step_cck();
            let mut expected = source[..raw_count.min(count) as usize].to_vec();
            while expected.len() < count as usize {
                let clock = expected.len() % 2 == 0;
                let previous_data = expected.last().copied().unwrap_or_default();
                expected.push(clock && !previous_data);
            }
            expected[0] = false;
            let compare = |track: &Track| {
                let (cells, packed) = track.packed_cells().unwrap();
                assert_eq!(track.timing(), TrackTiming::Grid { clock_hz: hz });
                assert_eq!(cells, count);
                for (bit, &value) in expected.iter().enumerate() {
                    assert_eq!(
                        packed[bit / 8] & (0x80 >> (bit % 8)) != 0,
                        value,
                        "{standard:?}, source {raw_count}, bit {bit}"
                    );
                }
                assert_eq!(magnetic_storage_bytes(track), Some((packed.len(), 0)));
            };
            compare(&drive.tracks(0).as_ref().unwrap()[0]);
            assert_eq!(drive.tracks(0).as_ref().unwrap()[1], Track::silent());

            // Close the erase gate and begin a separate equal-valued write.
            capture(&mut drive, |pins| pins.write_enable_high = true);
            drive.step_cck();
            for _ in 0..5 {
                drive.step_cck();
            }
            capture(&mut drive, |pins| {
                pins.write_enable_high = false;
                pins.write_data_high = false;
            });
            drive.step_cck();
            compare(&drive.tracks(0).as_ref().unwrap()[0]);
            capture(&mut drive, |pins| pins.write_enable_high = true);
            drive.step_cck();
            let snapshots = drive.take_floppy_recordings().into_snapshots();
            assert_eq!(snapshots.len(), 1);
            let closed = &snapshots[0];
            assert!(closed.normalized());
            assert_eq!(
                (closed.first_tick(), closed.count(), closed.sample(0)),
                (first_crossing, 1, (true, false))
            );
            compare(closed.track());
            for _ in first_crossing + 9..turn {
                let high = drive.pins.index_high;
                drive.step_cck();
                assert!(drive.pins.index_high || !high);
            }
            drive.step_cck();
            assert!(!drive.pins.index_high);
        }
    }
}

#[test]
fn gate_leaves_both_colliding_pulses_on_the_mounted_track() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let turn = hz / 5;
        let cells = UniformTrackGrid::new(hz).bit_count();
        let on_grid = turn.div_ceil(cells);
        assert_eq!(on_grid, 8);
        let off_grid = on_grid - 1;
        let original = Track::from_grid_cells(hz, marked_data(cells, &[0])).unwrap();
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(disk_with_tracks([original]).unwrap());
        spin_to_index(&mut drive, standard);
        drive.enable_floppy_recording_observer();
        for _ in 1..off_grid {
            drive.step_cck();
        }
        capture(&mut drive, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = false;
        });
        drive.step_cck();
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        let snapshots = drive.take_floppy_recordings().into_snapshots();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].sample(0), (false, true));
        assert_eq!(snapshots[0].track().exceptional_positions(), [off_grid]);
        assert_eq!(
            snapshots[0].track().impulse_positions(hz),
            [off_grid, on_grid]
        );
        for _ in on_grid..turn {
            drive.step_cck();
        }
        assert!(!drive.pins.index_high);
        let mut read = Vec::new();
        for angular in 0..turn {
            if !drive.pins.read_data_high {
                read.push(angular);
            }
            drive.step_cck();
        }
        assert_eq!(read, [off_grid, on_grid]);
    }
}

#[test]
fn repeated_seek_and_reset_can_normalize_both_heads_before_a_boundary() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let raw = Track::from_packed_revolution(8, vec![0x80]).unwrap();
    let mut unobserved = ScheduledFloppy::new(standard);
    unobserved
        .drive_mut(0)
        .insert_disk(disk_with_tracks([(); 160].map(|()| raw.clone())).unwrap());
    let mut observed = unobserved.clone();
    observed.enable_floppy_recording_observer();

    for drive in [&mut unobserved, &mut observed] {
        for cylinder in 0..14 {
            // The spindle begins accelerating on selection. A low write pin
            // can be accepted at the current angle before angular advance.
            capture(drive, |pins| pins.control = 0x7d);
            drive.step_cck();
            capture(drive, |pins| {
                pins.control = 0x75;
                pins.write_enable_high = false;
                pins.write_data_high = false;
            });
            drive.step_cck();
            capture(drive, |pins| pins.control = 0x71);
            drive.step_cck();
            if cylinder == 13 {
                drive.reset();
                break;
            }

            capture(drive, |pins| {
                pins.control = 0x74;
                pins.write_enable_high = true;
            });
            drive.step_cck();
            capture(drive, |pins| pins.control = 0x75);
            for _ in 0..10_641 {
                drive.step_cck();
            }
            assert_eq!(drive.drive(0).cylinder, cylinder + 1);
            drive.reset();
        }
    }

    assert_eq!(unobserved.recording_storage(), None);
    assert_eq!(observed.tracks(0), unobserved.tracks(0));
    let tracks = unobserved.tracks(0).as_ref().unwrap();
    assert!(tracks[..28]
        .iter()
        .all(|track| track.timing() == TrackTiming::Grid { clock_hz: hz }));
    for track in &tracks[..2] {
        assert!(track.pulse_at(0, hz));
        assert!(track.exceptional_positions().is_empty());
        let (cells, packed) = track.packed_cells().unwrap();
        assert_eq!(cells, 101_339);
        assert_ne!(packed[12_667] & 0x20, 0);
    }
    assert!(tracks[28..].iter().all(|track| track == &raw));
    let snapshots = observed.take_floppy_recordings().into_snapshots();
    assert_eq!(snapshots.len(), 28);
    for (surface, snapshot) in snapshots.iter().enumerate() {
        assert_eq!((snapshot.drive(), snapshot.surface()), (0, surface));
        assert!(snapshot.normalized());
        assert_eq!(snapshot.track(), &tracks[surface]);
    }
    assert!(unobserved.take_floppy_recordings().is_empty());
}
