mod common;
use common::{
    capture, disk_with_tracks, expect_no_changes, nominal_disk, pal_sector_disk,
    seek_inward_and_reset, short_raw_disk, spin_to_index, track_impulses, write_both_heads,
};
#[path = "support/magnetic_storage.rs"]
mod magnetic_storage;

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
    assert_eq!(drive.pending_track_count(), None);
    drive.set_connections([true, true, false, false]).unwrap();
    drive.drive_mut(1).insert_disk(disk);
    drive.drive_mut(1).write_protected = true;
    let original = drive.tracks(0).as_ref().unwrap()[0].clone();
    assert!(!original.pulse_at(0, clock));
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
    assert_eq!(track_impulses(&recorded, clock), [0]);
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
    assert_eq!(drive.tracks(0).as_ref().unwrap()[1], Track::silent());
    assert_eq!(drive.pending_track_count(), None);
    expect_no_changes(&mut drive);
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

fn local_geometry(standard: VideoStandard) -> (u32, u32) {
    match standard {
        VideoStandard::Pal => (709_379, 101_339),
        VideoStandard::Ntsc => (715_909, 102_272),
    }
}

fn cell_end(bit: u32, turn: u32, count: u32) -> u32 {
    ((u64::from(bit + 1) * u64::from(turn)).div_ceil(u64::from(count)) as u32) % turn
}

#[test]
fn raw_read_uses_declared_boundaries_and_ignores_padding_on_both_clocks() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let (turn, local) = local_geometry(standard);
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
            let mounted = &drive.tracks(0).as_ref().unwrap()[0];
            assert_eq!(mounted.timing(), TrackTiming::Uniform);
            assert_eq!(mounted.packed_cells(), Some((count, packed.as_slice())));
            spin_to_index(&mut drive, standard);
            let mut expected = marks.map(|bit| cell_end(bit, turn, count));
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
fn first_accepted_erase_or_equal_pulse_adopts_the_local_grid() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let (turn, count) = local_geometry(standard);
        let first_crossing = cell_end(0, turn, count);
        let second_crossing = cell_end(1, turn, count);
        for (raw_count, last_bit) in [
            (99_995, true),
            (99_994, false),
            (99_994, true),
            (102_807, true),
            (count, true),
        ] {
            let prefix_last = raw_count.min(count) - 1;
            let mut source = vec![false; raw_count as usize];
            for bit in [0, 1, 21, raw_count - 1, prefix_last - 1] {
                source[bit as usize] = true;
            }
            source[prefix_last as usize] = last_bit;
            let marks: Vec<_> = (0..raw_count).filter(|&bit| source[bit as usize]).collect();
            let mut raw_data = marked_data(raw_count, &marks);
            if raw_count % 8 != 0 {
                *raw_data.last_mut().unwrap() |= 0xff >> (raw_count % 8);
            }
            let raw = Track::from_packed_revolution(raw_count, raw_data.clone()).unwrap();
            let mut drive = ScheduledFloppy::new(standard);
            drive
                .drive_mut(0)
                .insert_disk(disk_with_tracks([raw]).unwrap());
            let assert_raw = |drive: &ScheduledFloppy| {
                let mounted = &drive.tracks(0).as_ref().unwrap()[0];
                assert_eq!(mounted.timing(), TrackTiming::Uniform);
                assert_eq!(
                    mounted.packed_cells(),
                    Some((raw_count, raw_data.as_slice()))
                );
                assert!(mounted.pulse_at(cell_end(0, turn, raw_count), hz));
                assert!(mounted.pulse_at(cell_end(1, turn, raw_count), hz));
                assert_eq!(drive.pending_track_count(), Some(0));
            };
            drive.enable_floppy_recording_observer();
            assert_raw(&drive);
            spin_to_index(&mut drive, standard);

            let mut protected = drive.clone();
            protected.drive_mut(0).write_protected = true;
            capture(&mut protected, |pins| pins.write_enable_high = false);
            for _ in 0..first_crossing {
                protected.step_cck();
            }
            assert_raw(&protected);
            expect_no_changes(&mut protected);

            for _ in 1..first_crossing {
                drive.step_cck();
            }
            let mut equal = drive.clone();
            for (drive, pulse) in [(&mut drive, false), (&mut equal, true)] {
                capture(drive, |pins| {
                    pins.write_enable_high = false;
                    pins.write_data_high = !pulse;
                });
                assert_raw(drive);
                drive.step_cck();

                let mut expected = source[..raw_count.min(count) as usize].to_vec();
                while expected.len() < count as usize {
                    let clock = expected.len() % 2 == 0;
                    let previous_data = expected.last().copied().unwrap_or_default();
                    expected.push(clock && !previous_data);
                }
                expected[0] = pulse;
                let expected_marks: Vec<_> =
                    (0..count).filter(|&bit| expected[bit as usize]).collect();
                let expected_data = marked_data(count, &expected_marks);
                let compare = |track: &Track| {
                    assert_eq!(track.timing(), TrackTiming::Grid { clock_hz: hz });
                    assert_eq!(
                        track.packed_cells(),
                        Some((count, expected_data.as_slice()))
                    );
                    assert_eq!(track.pulse_at(first_crossing, hz), pulse);
                    assert!(track.pulse_at(second_crossing, hz));
                    assert_eq!(
                        magnetic_storage_bytes(track),
                        Some((expected_data.len(), 0))
                    );
                };
                compare(&drive.tracks(0).as_ref().unwrap()[0]);
                assert_eq!(drive.tracks(0).as_ref().unwrap()[1], Track::silent());
                assert_eq!(drive.pending_track_count(), Some(1));
                assert!(drive.recording_pending(0));
                expect_no_changes(drive);

                capture(drive, |pins| pins.write_enable_high = true);
                drive.step_cck();
                let mut collected = 0;
                drive.collect_changed_tracks(|change| {
                    assert_eq!((change.drive, change.surface, change.clock_hz), (0, 0, hz));
                    compare(change.track);
                    collected += 1;
                });
                assert_eq!(collected, 1);
                assert_eq!(drive.pending_track_count(), Some(0));

                // With either first sample, the next INDEX starts at the same clock.
                for tick in first_crossing + 1..turn {
                    assert_eq!(drive.pins.index_high, tick >= turn.div_ceil(50));
                    drive.step_cck();
                }
                assert!(!drive.pins.index_high);
            }
        }
    }
}

#[test]
fn an_off_grid_write_and_erase_preserve_the_adjacent_grid_pulse() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let (turn, cells) = local_geometry(standard);
        let on_grid = cell_end(0, turn, cells);
        assert_eq!(on_grid, 8);
        let off_grid = on_grid - 1;
        let original = Track::from_grid_cells(hz, marked_data(cells, &[0])).unwrap();
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(disk_with_tracks([original.clone()]).unwrap());
        spin_to_index(&mut drive, standard);
        drive.enable_floppy_recording_observer();
        for _ in 1..off_grid {
            drive.step_cck();
        }
        capture(&mut drive, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = false;
        });
        assert_eq!(drive.tracks(0).as_ref().unwrap()[0], original);
        drive.step_cck();
        let original_packed = original.packed_cells();
        let compare = |track: &Track| {
            assert_eq!(track.packed_cells(), original_packed);
            assert_eq!(track.exceptional_positions(), [off_grid]);
            assert_eq!(track_impulses(track, hz), [off_grid, on_grid]);
        };
        compare(&drive.tracks(0).as_ref().unwrap()[0]);
        assert_eq!(drive.pending_track_count(), Some(1));
        expect_no_changes(&mut drive);
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        let mut collected = 0;
        drive.collect_changed_tracks(|change| {
            assert_eq!((change.drive, change.surface, change.clock_hz), (0, 0, hz));
            compare(change.track);
            collected += 1;
        });
        assert_eq!(collected, 1);
        let read_next_turn = |drive: &mut ScheduledFloppy| {
            for _ in on_grid..turn {
                drive.step_cck();
            }
            let mut read = Vec::new();
            for angular in 0..turn {
                assert_eq!(drive.pins.index_high, angular >= turn.div_ceil(50));
                if !drive.pins.read_data_high {
                    read.push(angular);
                }
                drive.step_cck();
            }
            assert!(!drive.pins.index_high);
            read
        };
        assert_eq!(read_next_turn(&mut drive), [off_grid, on_grid]);

        for _ in 1..off_grid {
            drive.step_cck();
        }
        capture(&mut drive, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = true;
        });
        compare(&drive.tracks(0).as_ref().unwrap()[0]);
        drive.step_cck();
        let erased = &drive.tracks(0).as_ref().unwrap()[0];
        assert_eq!(erased.packed_cells(), original_packed);
        assert!(erased.exceptional_positions().is_empty());
        assert_eq!(track_impulses(erased, hz), [on_grid]);
        assert_eq!(drive.pending_track_count(), Some(1));
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        let mut collected = 0;
        drive.collect_changed_tracks(|change| {
            assert_eq!((change.drive, change.surface, change.clock_hz), (0, 0, hz));
            assert_eq!(change.track.packed_cells(), original_packed);
            assert!(change.track.exceptional_positions().is_empty());
            assert_eq!(track_impulses(change.track, hz), [on_grid]);
            collected += 1;
        });
        assert_eq!(collected, 1);
        expect_no_changes(&mut drive);
        assert_eq!(read_next_turn(&mut drive), [on_grid]);
    }
}

#[test]
fn repeated_seek_and_reset_can_normalize_both_heads_before_a_boundary() -> Result<(), String> {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let raw = Track::from_packed_revolution(8, vec![0x80]).unwrap();
    let mut unobserved = ScheduledFloppy::new(standard);
    unobserved.drive_mut(0).insert_disk(short_raw_disk()?);
    let mut observed = unobserved.clone();
    observed.enable_floppy_recording_observer();

    for drive in [&mut unobserved, &mut observed] {
        for cylinder in 0..14 {
            write_both_heads(drive);
            if cylinder == 13 {
                drive.reset();
            } else {
                seek_inward_and_reset(drive);
            }
        }
    }

    assert_eq!(unobserved.pending_track_count(), None);
    assert_eq!(observed.pending_track_count(), Some(28));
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
    let mut seen = [false; 28];
    observed.collect_changed_tracks(|change| {
        assert_eq!((change.drive, change.clock_hz), (0, hz));
        assert!(!seen[change.surface]);
        seen[change.surface] = true;
        assert_eq!(change.track, &tracks[change.surface]);
    });
    assert_eq!(seen, [true; 28]);
    assert_eq!(observed.pending_track_count(), Some(0));
    expect_no_changes(&mut observed);
    expect_no_changes(&mut unobserved);
    Ok(())
}
