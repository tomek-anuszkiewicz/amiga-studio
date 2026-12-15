mod common;
use common::{capture, disk_with_tracks, next_index};
#[path = "support/magnetic_storage.rs"]
mod magnetic_storage;
#[path = "support/recording_before.rs"]
mod recording_before;

use config::floppy_geometry::UniformTrackGrid;
use config::VideoStandard;
use drive::{ScheduledFloppy, Track};
use floppy as drive;
use magnetic_storage::magnetic_storage_bytes;
use recording_before::track_before;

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

#[test]
fn full_turns_and_same_clock_side_change_and_reset_fit_the_atomic_reservation() -> Result<(), String>
{
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let hz = standard.color_clock_hz();
        let turn = hz / 5;
        let cells = UniformTrackGrid::new(hz).bit_count();
        let packed = cells.div_ceil(8) as usize;
        let exact_track = match standard {
            VideoStandard::Pal => 88_673,
            VideoStandard::Ntsc => 89_489,
        };
        let angular_bytes = turn.div_ceil(8) as usize;
        let blank = Track::from_seven_cck_cells(hz, vec![0; packed]).unwrap();
        let mut drives = four_recording_drives(standard, &blank)?;
        drives.enable_floppy_recording_observer_with_capacity(8);
        let reserve = drives.recording_storage().unwrap();
        assert_eq!(reserve.gate_capacity, 8);
        assert_eq!(reserve.active_capacity_bytes, 4 * angular_bytes);
        assert_eq!(reserve.sample_capacity, 4 * angular_bytes + 4);

        capture(&mut drives, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = false;
        });
        for _ in 0..turn {
            drives.step_cck();
        }
        capture(&mut drives, |pins| pins.write_enable_high = true);
        drives.step_cck();
        let full = drives.recording_storage().unwrap();
        assert_eq!(full.gates, 4);
        assert_eq!(full.sample_bytes, 4 * angular_bytes);

        capture(&mut drives, |pins| pins.control = 0x07);
        drives.step_cck();
        assert_eq!(drives.recording_storage().unwrap(), full);
        let filled = drives.take_floppy_recordings().into_snapshots();
        assert_eq!(filled.len(), 4);
        for (drive, snapshot) in filled.iter().enumerate() {
            assert_eq!(
                (snapshot.drive(), snapshot.surface(), snapshot.count()),
                (drive, 1, turn)
            );
            assert_eq!(
                magnetic_storage_bytes(snapshot.track()),
                Some((packed, exact_track - packed))
            );
            assert!(snapshot.impulse_positions().iter().copied().eq(0..turn));
        }
        assert_eq!(drives.recording_storage().unwrap(), reserve);
        next_index(&mut drives, standard);

        capture(&mut drives, |pins| pins.write_enable_high = false);
        for offset in 0..turn {
            drives.step_cck();
            if offset == turn / 2 {
                assert!(drives.take_floppy_recordings().is_empty());
            }
        }
        // Revisit position one after INDEX and cancel its earlier pulse.
        capture(&mut drives, |pins| pins.write_data_high = true);
        drives.step_cck();
        capture(&mut drives, |pins| pins.control = 0x03);
        drives.step_cck();
        drives.reset();
        let closed = drives.recording_storage().unwrap();
        assert_eq!(
            (closed.gates, closed.sample_bytes),
            (8, 4 * angular_bytes + 4)
        );
        let snapshots = drives.take_floppy_recordings().into_snapshots();
        assert_eq!(snapshots.len(), 8);
        for (order, snapshot) in snapshots.iter().enumerate() {
            let surface = order / 4;
            assert_eq!((snapshot.drive(), snapshot.surface()), (order % 4, surface));
            let erased = if surface == 0 { 1 } else { 2 };
            let expected = (0..turn).filter(|tick| *tick != erased);
            assert!(snapshot.impulse_positions().iter().copied().eq(expected));
            assert_eq!(
                magnetic_storage_bytes(snapshot.track()),
                Some((packed, exact_track - packed))
            );
            if surface == 0 {
                assert_eq!(
                    (snapshot.first_tick(), snapshot.count(), snapshot.sample(0)),
                    (1, turn, (false, false))
                );
            } else {
                assert_eq!(
                    (snapshot.first_tick(), snapshot.count(), snapshot.sample(0)),
                    (2, 1, (true, false))
                );
            }
        }
        assert_eq!(drives.recording_storage().unwrap(), reserve);
        assert!(drives.take_floppy_recordings().is_empty());
    }

    Ok(())
}

#[test]
fn detached_gates_keep_their_closure_surfaces_through_wrap_overlap_and_eject() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    let mut packed = vec![0; 12_668];
    packed[0] = 0x80; // A pulse at the first trailing boundary, tick +10.
    packed[12_667] = 0x20; // A pulse at the last trailing boundary, tick -3.
    let track = Track::from_seven_cck_cells(hz, packed).unwrap();
    let mut observed = ScheduledFloppy::new(standard);
    observed
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track]).expect("assemble test disk"));
    common::spin_to_index(&mut observed, standard);
    for _ in 1..turn {
        observed.step_cck();
    }
    // Seed a pulse at INDEX before observing the overlapping writes that erase it.
    capture(&mut observed, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
    observed.step_cck();
    capture(&mut observed, |pins| pins.write_enable_high = true);
    observed.step_cck();
    next_index(&mut observed, standard);
    let mut disabled = observed.clone();
    observed.enable_floppy_recording_observer();

    let script = |drive: &mut ScheduledFloppy| {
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
        capture(drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        next_index(drive, standard);
        for pulse in [false, false, true] {
            capture(drive, |pins| {
                pins.write_enable_high = false;
                pins.write_data_high = !pulse;
            });
            drive.step_cck();
        }
    };
    script(&mut observed);
    script(&mut disabled);
    assert_eq!(disabled.recording_storage(), None);
    assert!(disabled.take_floppy_recordings().is_empty());
    assert_eq!(observed.tracks(0), disabled.tracks(0));
    assert_eq!(observed.pins, disabled.pins);

    // The second gate has erased the pulse at +1 and recorded a new one at +3.
    // The first drain must see the earlier surface and leave the erase gate open.
    let earlier = observed.take_floppy_recordings();
    assert!(observed.take_floppy_recordings().is_empty());
    let mut readback = observed.clone();
    for drive in [&mut readback, &mut disabled] {
        capture(drive, |pins| pins.write_enable_high = true);
    }
    for _ in 0..turn {
        readback.step_cck();
        disabled.step_cck();
        assert_eq!(disabled.pins, readback.pins);
    }
    assert!(disabled.take_floppy_recordings().is_empty());

    // The host finishes the open gate before ejection detaches its samples.
    observed.finish_floppy_recording(0);
    assert_eq!(observed.recording_storage().unwrap().gates, 1);
    observed.drive_mut(0).eject_disk();
    assert_eq!(observed.recording_storage().unwrap().gates, 0);
    assert!(observed.tracks(0).is_none());
    let later = observed.take_floppy_recordings();
    assert!(observed.take_floppy_recordings().is_empty());

    let assert_snapshot = |gates: floppy::MagneticRecordings, expected: &[u32]| {
        let snapshots = gates.into_snapshots();
        assert_eq!(snapshots.len(), 1);
        let snapshot = &snapshots[0];
        assert_eq!(
            (snapshot.drive(), snapshot.surface(), snapshot.clock_hz()),
            (0, 0, hz)
        );
        assert_eq!(snapshot.impulse_positions(), expected);
    };
    assert_snapshot(earlier.clone(), &[1, 10, turn - 3]);
    assert_snapshot(later.clone(), &[3, 10, turn - 3]);

    let inspect = |gate: &mut floppy::MagneticRecording<'_>| {
        let header = (
            gate.drive(),
            gate.surface(),
            gate.clock_hz(),
            gate.first_tick(),
            gate.count(),
        );
        let samples: Vec<_> = (0..gate.count())
            .map(|offset| gate.sample(offset))
            .collect();
        let neighboring_ticks = [turn - 1, 0, 1, 2, 3];
        let probe_after = || neighboring_ticks.map(|tick| gate.track().pulse_at(tick, hz));
        let after = probe_after();
        let before = neighboring_ticks.map(track_before(gate));
        assert_eq!(probe_after(), after, "re-read the same closure");
        (header, samples, before, after)
    };
    assert_eq!(
        earlier.map(inspect),
        [(
            (0, 0, hz, turn - 1, 4),
            vec![(false, false), (true, false), (false, true), (false, false)],
            [false, true, false, false, false],
            [false, false, true, false, false],
        )]
    );
    assert_eq!(
        later.map(inspect),
        [(
            (0, 0, hz, 1, 3),
            vec![(true, false), (false, false), (false, true)],
            [false, false, true, false, false],
            [false, false, false, false, true],
        )]
    );
}

#[test]
fn closing_an_unchanged_gate_leaves_no_track_snapshot() {
    let standard = VideoStandard::Ntsc;
    let mut packed = vec![0; 12_784];
    packed[0] = 0x80; // The only pulse is at tick +9 from INDEX in NTSC.
    let track = Track::from_seven_cck_cells(standard.color_clock_hz(), packed).unwrap();
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track]).unwrap());
    common::spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();
    capture(&mut drive, |pins| pins.write_enable_high = false);
    for tick in 1..=12 {
        capture(&mut drive, |pins| pins.write_data_high = tick != 9);
        drive.step_cck();
    }
    assert!(drive.take_floppy_recordings().into_snapshots().is_empty());

    capture(&mut drive, |pins| pins.write_enable_high = true);
    drive.step_cck();
    assert_eq!(drive.recording_storage().unwrap().gates, 1);
    assert!(drive.take_floppy_recordings().into_snapshots().is_empty());
}

#[test]
fn boundary_collection_adopts_detached_versions_first() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let blank = Track::from_seven_cck_cells(hz, vec![0; 12_668]).unwrap();
    let mut tiny = ScheduledFloppy::new(standard);
    tiny.drive_mut(0)
        .insert_disk(disk_with_tracks([blank]).unwrap());
    common::spin_to_index(&mut tiny, standard);
    let mut ample = tiny.clone();
    tiny.enable_floppy_recording_observer_with_capacity(1);
    ample.enable_floppy_recording_observer_with_capacity(64);

    let pulse = |drive: &mut ScheduledFloppy| {
        capture(drive, |pins| {
            pins.write_data_high = false;
            pins.write_enable_high = false;
        });
    };
    let close = |drive: &mut ScheduledFloppy| {
        capture(drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
    };
    for drive in [&mut tiny, &mut ample] {
        pulse(drive);
        drive.step_cck();
        close(drive);
    }
    assert!(tiny.recording_pending(0));
    let mut adopted =
        ScheduledFloppy::from_state(tiny.with_track_storage(|i| tiny.tracks(i).clone()), 0);
    adopted.reuse_floppy_recording_observer(&mut tiny);
    assert!(tiny.take_floppy_recordings().is_empty());
    assert_eq!(adopted.recording_storage().unwrap().gates, 0);
    assert!(adopted.recording_pending(0));

    let mut adopted_versions = Vec::new();
    for _ in 1..64 {
        for drive in [&mut adopted, &mut ample] {
            pulse(drive);
            drive.step_cck();
            close(drive);
        }
        adopted_versions.extend(adopted.take_floppy_recordings().into_snapshots());
    }
    let ample_versions = ample.take_floppy_recordings().into_snapshots();
    assert_eq!(adopted_versions, ample_versions);
    assert_eq!(adopted_versions.len(), 64);
    for (index, snapshot) in adopted_versions.iter().enumerate() {
        let expected = (1..=index * 2 + 1).step_by(2).map(|tick| tick as u32);
        assert!(snapshot.impulse_positions().iter().copied().eq(expected));
    }
    assert!(adopted.take_floppy_recordings().is_empty());
}

#[test]
#[should_panic(expected = "Floppy recording queue overflow on DF0: 1 of 1 gates")]
fn exceeding_the_fixed_reservation_panics_at_the_second_closure() {
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(disk_with_tracks([Track::silent()]).unwrap());
    common::spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer_with_capacity(1);
    for _ in 0..2 {
        capture(&mut drive, |pins| pins.write_enable_high = false);
        drive.step_cck();
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
    }
}

#[test]
fn four_carried_turns_and_two_full_slices_fill_the_reservation_in_order() -> Result<(), String> {
    const INTERVAL_CCKS: u32 = 144_000;
    let standard = VideoStandard::Ntsc;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    let blank = Track::from_seven_cck_cells(hz, vec![0; 12_784])?;
    let mut drives = four_recording_drives(standard, &blank)?;
    drives.enable_floppy_recording_observer();
    let reserved = drives.recording_storage().unwrap();
    let expected_gates = 4 * (INTERVAL_CCKS as usize + 1);
    let expected_bytes = 4 * (turn.div_ceil(8) + INTERVAL_CCKS) as usize;
    assert_eq!(reserved.gate_capacity, expected_gates);
    assert_eq!(reserved.sample_capacity, expected_bytes);

    capture(&mut drives, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
    drives.step_cck();
    capture(&mut drives, |pins| pins.write_data_high = true);
    for tick in 2..=turn {
        drives.step_cck();
        if tick % INTERVAL_CCKS == 0 {
            assert!(drives.take_floppy_recordings().is_empty());
        }
    }
    assert!(drives.take_floppy_recordings().is_empty());

    // Alternate SIDE each clock. Reset closes the final four writes without
    // advancing the spindle, so every accepted clock contributes a closure.
    for tick in 1..=INTERVAL_CCKS {
        capture(&mut drives, |pins| {
            pins.control = if tick % 2 == 0 { 0x03 } else { 0x07 };
            pins.write_data_high = tick != INTERVAL_CCKS;
        });
        drives.step_cck();
    }
    drives.reset();
    let occupied = drives.recording_storage().unwrap();
    assert_eq!(occupied.gates, expected_gates);
    assert_eq!(occupied.sample_bytes, expected_bytes);

    let records = drives.take_floppy_recordings();
    assert_eq!(drives.recording_storage().unwrap(), reserved);
    assert!(drives.take_floppy_recordings().is_empty());
    let mut order = 0;
    records.map(|record| {
        let tick = (order / 4) as u32;
        let surface = usize::from(tick % 2 == 0);
        assert_eq!((record.drive(), record.surface()), (order % 4, surface));
        if tick == 0 {
            assert_eq!((record.first_tick(), record.count()), (1, turn));
            assert_eq!(record.sample(0), (false, true));
        } else {
            assert_eq!((record.first_tick(), record.count()), (tick, 1));
            assert_eq!(record.sample(0), (false, tick == INTERVAL_CCKS));
        }
        assert_eq!(record.track().pulse_at(1, hz), surface == 1);
        assert_eq!(
            record.track().pulse_at(INTERVAL_CCKS, hz),
            tick == INTERVAL_CCKS
        );
        order += 1;
    });
    assert_eq!(order, expected_gates);
    Ok(())
}
