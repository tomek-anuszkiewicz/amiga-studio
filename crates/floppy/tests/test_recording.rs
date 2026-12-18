mod common;
use common::{
    capture, disk_with_tracks, expect_no_changes, next_index, prepare_lower_head_write,
    seek_inward_and_reset, short_raw_disk, spin_to_index, track_impulses, write_both_heads,
};
#[path = "support/magnetic_storage.rs"]
mod magnetic_storage;

use config::floppy_geometry::UniformTrackGrid;
use config::VideoStandard;
use drive::{ScheduledFloppy, Track};
use floppy as drive;
use magnetic_storage::magnetic_storage_bytes;

fn four_recording_drives(
    standard: VideoStandard,
    track: &Track,
) -> Result<ScheduledFloppy, String> {
    let mut drives = ScheduledFloppy::new(standard);
    drives.set_connections([true; 4])?;
    for index in 0..4 {
        drives
            .drive_mut(index)
            .insert_disk(disk_with_tracks([track.clone(), track.clone()])?);
    }
    capture(&mut drives, |pins| pins.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |pins| pins.control = 0x03); // SIDE 1 on all four drives.
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        drives.step_cck();
    }
    next_index(&mut drives, standard);
    Ok(drives)
}

fn close_write(drive: &mut ScheduledFloppy) {
    capture(drive, |pins| pins.write_enable_high = true);
    drive.step_cck();
}

#[test]
fn full_turns_and_same_clock_side_change_and_reset_collect_both_surfaces() -> Result<(), String> {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let turn = hz / 5;
        let cells = UniformTrackGrid::new(hz).bit_count();
        let packed = cells.div_ceil(8) as usize;
        let exact_track = match standard {
            VideoStandard::Pal => 88_673,
            VideoStandard::Ntsc => 89_489,
        };
        let blank = Track::from_grid_cells(hz, vec![0; packed])?;
        let mut drives = four_recording_drives(standard, &blank)?;
        drives.enable_floppy_recording_observer();

        capture(&mut drives, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = false;
        });
        for _ in 0..turn {
            drives.step_cck();
        }
        close_write(&mut drives);
        assert_eq!(drives.pending_track_count(), Some(4));

        capture(&mut drives, |pins| pins.control = 0x07);
        drives.step_cck();
        assert_eq!(drives.pending_track_count(), Some(4));
        let mut collected = [false; 4];
        drives.collect_changed_tracks(|change| {
            assert_eq!(change.surface, 1);
            assert_eq!(change.clock_hz, hz);
            assert!(!collected[change.drive]);
            collected[change.drive] = true;
            assert_eq!(
                magnetic_storage_bytes(change.track),
                Some((packed, exact_track - packed))
            );
            assert!(track_impulses(change.track, hz).into_iter().eq(0..turn));
        });
        assert_eq!(collected, [true; 4]);
        assert_eq!(drives.pending_track_count(), Some(0));
        next_index(&mut drives, standard);

        capture(&mut drives, |pins| pins.write_enable_high = false);
        for offset in 0..turn {
            drives.step_cck();
            if offset == turn / 2 {
                assert_eq!(drives.pending_track_count(), Some(4));
                expect_no_changes(&mut drives);
            }
        }
        // Revisit position one after INDEX and cancel its earlier pulse.
        capture(&mut drives, |pins| pins.write_data_high = true);
        drives.step_cck();
        capture(&mut drives, |pins| pins.control = 0x03);
        drives.step_cck();
        drives.reset();

        assert_eq!(drives.pending_track_count(), Some(8));
        let mut collected = [[false; 2]; 4];
        drives.collect_changed_tracks(|change| {
            assert_eq!(change.clock_hz, hz);
            let seen = &mut collected[change.drive][change.surface];
            assert!(!*seen);
            *seen = true;
            let erased = if change.surface == 0 { 1 } else { 2 };
            let expected = (0..turn).filter(|tick| *tick != erased);
            assert!(track_impulses(change.track, hz).into_iter().eq(expected));
            assert_eq!(
                magnetic_storage_bytes(change.track),
                Some((packed, exact_track - packed))
            );
        });
        assert_eq!(collected, [[true; 2]; 4]);
        assert_eq!(drives.pending_track_count(), Some(0));
        expect_no_changes(&mut drives);
    }

    Ok(())
}

#[test]
fn reopened_track_collects_only_its_latest_closed_state_after_wrap_and_overlap() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let turn = 709_379;
    let mut packed = vec![0; 12_668];
    packed[0] = 0x80; // A pulse at the first trailing boundary, tick +8.
    packed[12_667] = 0x40; // A pulse at the penultimate boundary, tick -7.
    let track = Track::from_grid_cells(hz, packed).unwrap();
    let mut observed = ScheduledFloppy::new(standard);
    observed
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track]).expect("assemble test disk"));
    spin_to_index(&mut observed, standard);
    for _ in 1..turn {
        observed.step_cck();
    }
    // Seed a pulse at INDEX before observing the overlapping writes that erase it.
    capture(&mut observed, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
    observed.step_cck();
    close_write(&mut observed);
    next_index(&mut observed, standard);
    let mut disabled = observed.clone();
    observed.enable_floppy_recording_observer();

    let script = |drive: &mut ScheduledFloppy| {
        let pulses =
            |drive: &ScheduledFloppy| track_impulses(&drive.tracks(0).as_ref().unwrap()[0], hz);
        assert_eq!(pulses(drive), [0, 8, turn - 7]);
        for _ in 0..turn - 2 {
            drive.step_cck();
        }
        for pulse in [false, false, true, false] {
            capture(drive, |pins| {
                pins.write_enable_high = false;
                pins.write_data_high = !pulse;
            });
            drive.step_cck();
        }
        assert_eq!(pulses(drive), [1, 8, turn - 7]);
        close_write(drive);
        next_index(drive, standard);
        for pulse in [false, false, true] {
            capture(drive, |pins| {
                pins.write_enable_high = false;
                pins.write_data_high = !pulse;
            });
            drive.step_cck();
        }
        assert_eq!(pulses(drive), [3, 8, turn - 7]);
    };
    script(&mut observed);
    script(&mut disabled);
    assert_eq!(disabled.pending_track_count(), None);
    expect_no_changes(&mut disabled);
    assert_eq!(observed.tracks(0), disabled.tracks(0));
    assert_eq!(observed.pins, disabled.pins);

    assert_eq!(observed.pending_track_count(), Some(1));
    assert!(observed.recording_pending(0));
    assert!(!observed.has_eligible_track_changes(0));
    expect_no_changes(&mut observed);
    expect_no_changes(&mut observed);
    assert_eq!(observed.pending_track_count(), Some(1));

    let mut ejected = observed.clone();
    ejected.drive_mut(0).eject_disk();
    assert!(ejected.tracks(0).is_none());
    assert_eq!(ejected.pending_track_count(), Some(0));
    assert!(!ejected.recording_pending(0));
    expect_no_changes(&mut ejected);

    for drive in [&mut observed, &mut disabled] {
        close_write(drive);
    }
    assert!(observed.has_eligible_track_changes(0));
    let mut collected = Vec::new();
    observed.collect_changed_tracks(|change| {
        assert_eq!((change.drive, change.surface, change.clock_hz), (0, 0, hz));
        collected.push(track_impulses(change.track, hz));
    });
    assert_eq!(collected, [vec![3, 8, turn - 7]]);
    assert_eq!(observed.pending_track_count(), Some(0));
    assert!(!observed.recording_pending(0));
    expect_no_changes(&mut observed);
    for _ in 0..turn {
        observed.step_cck();
        disabled.step_cck();
        assert_eq!(disabled.pins, observed.pins);
    }
    expect_no_changes(&mut disabled);
}

#[test]
fn replaying_equal_samples_on_a_grid_leaves_no_pending_track() {
    let standard = VideoStandard::Ntsc;
    let hz = standard.color_clock_hz();
    let mut packed = vec![0; 12_784];
    packed[0] = 0x80; // The only pulse is at tick +8 from INDEX in NTSC.
    let track = Track::from_grid_cells(hz, packed).unwrap();
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track.clone(), Track::silent()]).unwrap());
    spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();

    capture(&mut drive, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = true;
    });
    for tick in 1..=12 {
        capture(&mut drive, |pins| pins.write_data_high = tick != 8);
        drive.step_cck();
        assert_eq!(drive.pending_track_count(), Some(0));
        assert_eq!(drive.tracks(0).as_ref().unwrap()[0], track);
    }
    assert!(drive.recording_pending(0));
    expect_no_changes(&mut drive);
    close_write(&mut drive);
    assert!(!drive.recording_pending(0));

    capture(&mut drive, |pins| {
        pins.control = 0x73;
        pins.write_enable_high = false;
    });
    drive.step_cck();
    assert_eq!(drive.tracks(0).as_ref().unwrap()[1], Track::silent());
    close_write(&mut drive);
    assert_eq!(drive.pending_track_count(), Some(0));
    expect_no_changes(&mut drive);
}

#[test]
fn observation_reuse_does_not_republish_outgoing_work() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let blank = Track::from_grid_cells(hz, vec![0; 12_668]).unwrap();
    let mut outgoing = ScheduledFloppy::new(standard);
    outgoing
        .drive_mut(0)
        .insert_disk(disk_with_tracks([blank]).unwrap());
    spin_to_index(&mut outgoing, standard);
    let mut continuous = outgoing.clone();
    outgoing.enable_floppy_recording_observer();
    continuous.enable_floppy_recording_observer();

    let write = |drive: &mut ScheduledFloppy| {
        capture(drive, |pins| {
            pins.write_data_high = false;
            pins.write_enable_high = false;
        });
        drive.step_cck();
        close_write(drive);
    };
    for drive in [&mut outgoing, &mut continuous] {
        write(drive);
    }

    let collect_pulses = |drive: &mut ScheduledFloppy| {
        let mut pulses = Vec::new();
        drive.collect_changed_tracks(|change| {
            assert_eq!((change.drive, change.surface, change.clock_hz), (0, 0, hz));
            pulses.push(track_impulses(change.track, hz));
        });
        pulses
    };
    let first = collect_pulses(&mut outgoing);
    assert_eq!(first, [vec![1]]);
    let mut restored = ScheduledFloppy::from_state(
        outgoing.with_track_storage(|drive| outgoing.tracks(drive).clone()),
        0,
    );
    write(&mut outgoing);
    assert!(outgoing.has_eligible_track_changes(0));
    restored.reuse_floppy_recording_observer(&mut outgoing);
    assert_eq!(outgoing.pending_track_count(), None);
    expect_no_changes(&mut outgoing);
    assert_eq!(restored.pending_track_count(), Some(0));
    assert!(!restored.recording_pending(0));
    expect_no_changes(&mut restored);

    for writes in 2..=64 {
        for drive in [&mut restored, &mut continuous] {
            write(drive);
            assert_eq!(drive.pending_track_count(), Some(1));
        }
        let expected: Vec<_> = (1..=writes * 2 - 1).step_by(2).collect();
        let continuous_prefix = track_impulses(&continuous.tracks(0).as_ref().unwrap()[0], hz);
        assert_eq!(continuous_prefix, expected);
        assert_eq!(collect_pulses(&mut restored), [continuous_prefix]);
    }
    assert_eq!(
        collect_pulses(&mut continuous),
        [(1..=127).step_by(2).collect::<Vec<_>>()]
    );
    assert_eq!(first, [vec![1]]);
    expect_no_changes(&mut restored);
    expect_no_changes(&mut continuous);
}

#[test]
fn thirty_distinct_changed_surfaces_fit_and_the_next_one_panics() -> Result<(), String> {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let mut drive = ScheduledFloppy::new(standard);
    drive.drive_mut(0).insert_disk(short_raw_disk()?);
    drive.enable_floppy_recording_observer();

    // Deliberately withhold collection across many head moves and resets.
    for cylinder in 0..15 {
        write_both_heads(&mut drive);
        assert_eq!(drive.pending_track_count(), Some(2 * (cylinder + 1)));
        if cylinder == 14 {
            drive.reset();
        } else {
            seek_inward_and_reset(&mut drive);
        }
    }

    spin_to_index(&mut drive, standard);
    assert!(!drive.tracks(0).as_ref().unwrap()[28].pulse_at(1, hz));
    capture(&mut drive, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
    drive.step_cck();
    assert!(drive.tracks(0).as_ref().unwrap()[28].pulse_at(1, hz));
    assert_eq!(drive.pending_track_count(), Some(30));

    let mut collected = drive.clone();
    seek_inward_and_reset(&mut collected);
    let tracks = collected.tracks(0).as_ref().unwrap()[..30].to_vec();
    let mut seen = [false; 30];
    collected.collect_changed_tracks(|change| {
        assert_eq!((change.drive, change.clock_hz), (0, hz));
        assert!(!seen[change.surface]);
        seen[change.surface] = true;
        assert_eq!(change.track, &tracks[change.surface]);
    });
    assert_eq!(seen, [true; 30]);
    assert_eq!(collected.pending_track_count(), Some(0));
    expect_no_changes(&mut collected);
    write_both_heads(&mut collected);
    collected.reset();
    let mut reused = Vec::new();
    collected.collect_changed_tracks(|change| reused.push((change.drive, change.surface)));
    reused.sort_unstable();
    assert_eq!(reused, [(0, 30), (0, 31)]);
    expect_no_changes(&mut collected);

    seek_inward_and_reset(&mut drive);
    prepare_lower_head_write(&mut drive);
    assert_eq!(drive.pending_track_count(), Some(30));
    let failure = std::panic::catch_unwind(move || drive.step_cck())
        .expect_err("changing surface 30 must overflow the changed-track list");
    assert_eq!(
        failure.downcast_ref::<String>().map(String::as_str),
        Some("Floppy changed-track list overflow on DF0: surface 30 exceeds capacity 30")
    );
    Ok(())
}

#[test]
fn four_carried_turns_and_two_full_slices_collect_only_the_changed_side() -> Result<(), String> {
    const INTERVAL_CCKS: u32 = 144_000;
    let standard = VideoStandard::Ntsc;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    let blank = Track::from_grid_cells(hz, vec![0; 12_784])?;
    let mut drives = four_recording_drives(standard, &blank)?;
    drives.enable_floppy_recording_observer();

    capture(&mut drives, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
    drives.step_cck();
    capture(&mut drives, |pins| pins.write_data_high = true);
    for tick in 2..=turn {
        drives.step_cck();
        if tick % INTERVAL_CCKS == 0 {
            assert_eq!(drives.pending_track_count(), Some(4));
            expect_no_changes(&mut drives);
        }
    }
    expect_no_changes(&mut drives);

    // Alternate SIDE each clock. Reset closes the final four writes without
    // advancing the spindle.
    for tick in 1..=INTERVAL_CCKS {
        capture(&mut drives, |pins| {
            pins.control = if tick % 2 == 0 { 0x03 } else { 0x07 };
            pins.write_data_high = tick != INTERVAL_CCKS;
        });
        drives.step_cck();
    }
    drives.reset();
    assert_eq!(drives.pending_track_count(), Some(4));
    let mut collected = [false; 4];
    drives.collect_changed_tracks(|change| {
        assert_eq!((change.surface, change.clock_hz), (1, hz));
        assert!(!collected[change.drive]);
        collected[change.drive] = true;
        assert_eq!(track_impulses(change.track, hz), [1, INTERVAL_CCKS]);
    });
    assert_eq!(collected, [true; 4]);
    for drive in 0..4 {
        assert_eq!(drives.tracks(drive).as_ref().unwrap()[0], blank);
    }
    assert_eq!(drives.pending_track_count(), Some(0));
    expect_no_changes(&mut drives);
    Ok(())
}
