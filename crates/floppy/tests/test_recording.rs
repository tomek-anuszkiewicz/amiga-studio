mod common;
use common::{capture, disk_with_tracks, next_index};

use config::VideoStandard;
use drive::{ScheduledFloppy, Track};
use floppy as drive;

fn four_recording_drives(
    standard: VideoStandard,
    track: &Track,
) -> Result<ScheduledFloppy, String> {
    let mut drives = ScheduledFloppy::new(standard);
    assert!(drives.set_connections([true; 4]).is_ok());
    drives.enable_floppy_recording_observer();
    for index in 0..4 {
        drives
            .drive_mut(index)
            .insert_disk(disk_with_tracks([track.clone()])?);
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
fn a_full_turn_that_exceeds_the_packed_byte_limit_leaves_both_queues_intact() {
    let standard = VideoStandard::Ntsc;
    let lap = standard.color_clock_hz() / 5;
    let track = Track::from_packed_revolution(128, vec![0; 16]).unwrap();
    let mut drives =
        four_recording_drives(standard, &track).expect("assemble four recording drives");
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
fn detached_gates_keep_their_closure_surfaces_through_wrap_overlap_and_eject() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    let mut packed = [0; 12_500];
    packed[0] = 0x80; // A pulse at the first trailing boundary, tick +8.
    packed[12_499] = 0x81; // Pulses at tick -49 and at INDEX.
    let track = Track::from_nominal_cells(&packed).unwrap();
    let mut observed = ScheduledFloppy::new(standard);
    observed
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track]).expect("assemble test disk"));
    common::spin_to_index(&mut observed, standard);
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
    assert_snapshot(earlier.clone(), &[1, 8, turn - 49]);
    assert_snapshot(later.clone(), &[3, 8, turn - 49]);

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
        let probe = |track: &Track| [turn - 1, 0, 1, 2, 3].map(|tick| track.pulse_at(tick, hz));
        let after = probe(gate.track());
        let before = probe(gate.track_before());
        assert_eq!(probe(gate.track()), after, "re-read the same closure");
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
    let mut packed = [0; 12_500];
    packed[0] = 0x80; // The only pulse is at tick +8 from INDEX in NTSC.
    let track = Track::from_nominal_cells(&packed).unwrap();
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(disk_with_tracks([track]).unwrap());
    common::spin_to_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();
    capture(&mut drive, |pins| pins.write_enable_high = false);
    for tick in 1..=12 {
        capture(&mut drive, |pins| pins.write_data_high = tick != 8);
        drive.step_cck();
    }
    assert!(drive.take_floppy_recordings().into_snapshots().is_empty());

    capture(&mut drive, |pins| pins.write_enable_high = true);
    drive.step_cck();
    assert_eq!(drive.recording_storage().unwrap().gates, 1);
    assert!(drive.take_floppy_recordings().into_snapshots().is_empty());
}
