mod common;
use common::{capture, disk_with_tracks};

use config::VideoStandard;
use drive::{ScheduledFloppy, Track};
use floppy as drive;

fn next_index(controller: &mut ScheduledFloppy, standard: VideoStandard) {
    assert!((0..=standard.color_clock_hz() / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    }));
}

#[test]
fn read_pulse_and_track_zero_arrive_together_in_either_drive_order() {
    let standard = VideoStandard::Pal;
    let turn = standard.color_clock_hz() / 5;
    // Bit 63 of 128 crosses the reading head exactly halfway through the turn.
    let mut data = vec![0; 16];
    data[7] = 1;
    let blank = Track::from_packed_revolution(128, vec![0; 16]).unwrap();
    let pulse = Track::from_packed_revolution(128, data).unwrap();
    for reading_drive in [0, 1] {
        let moving_drive = 1 - reading_drive;
        let mut drives = ScheduledFloppy::new(standard);
        drives.set_connections([true, true, false, false]).unwrap();
        drives.drive_mut(reading_drive).insert_disk(
            disk_with_tracks([blank.clone(), blank.clone(), pulse.clone()])
                .expect("assemble test disk"),
        );
        drives
            .drive_mut(moving_drive)
            .insert_disk(disk_with_tracks(vec![blank.clone(); 3]).expect("assemble test disk"));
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
fn pulse_at_index_belongs_to_the_drive_that_emitted_it() {
    let standard = VideoStandard::Pal;
    for reader in 0..2 {
        let mut drives = ScheduledFloppy::new(standard);
        drives.set_connections([true, true, false, false]).unwrap();
        for drive in 0..2 {
            let last_bit = u8::from(drive == reader);
            let track = Track::from_packed_revolution(16, vec![0, last_bit]).unwrap();
            drives
                .drive_mut(drive)
                .insert_disk(disk_with_tracks([track]).expect("assemble test disk"));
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

#[test]
fn detached_gates_keep_their_closure_surfaces_through_wrap_overlap_and_eject() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let turn = hz / 5;
    let mut packed = [0; 12_500];
    packed[12_499] = 1; // The last nominal cell's transition is at INDEX.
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
fn prepared_tracks_reject_incomplete_or_excess_dimensions() {
    assert!(Track::from_nominal_cells(&[0; 12_499]).is_err());
    assert!(Track::from_nominal_cells(&[0; 12_501]).is_err());
    assert!(Track::from_packed_revolution(0, vec![]).is_err());
    assert!(Track::from_packed_revolution(9, vec![0]).is_err());
    assert!(Track::from_packed_revolution(8, vec![0; 2]).is_err());
    let track = Track::from_nominal_cells(&[0; 12_500]).unwrap();
    assert!(floppy::FloppyDisk::from_tracks(vec![track.clone(); 159]).is_err());
    assert!(floppy::FloppyDisk::from_tracks(vec![track; 161]).is_err());
}
