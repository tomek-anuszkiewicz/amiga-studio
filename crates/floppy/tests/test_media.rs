mod common;
use common::{capture, nominal_disk, spin_to_index};

use drive::ScheduledFloppy;
use floppy as drive;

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
    drive
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
    assert!(drive.recording_storage().is_none());
    drive.set_connections([true, true, false, false]).unwrap();
    drive
        .drive_mut(1)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
            .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
fn each_step_travels_for_three_ms_and_the_last_head_settles_for_fifteen_ms() {
    let standard = config::VideoStandard::Pal;
    let mut start = ScheduledFloppy::new(standard);
    start
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
    spin_to_index(&mut start, standard);
    capture(&mut start, |inputs| inputs.control = 0x75); // Set inward direction separately.
    for _ in 0..10 {
        start.step_cck();
    }
    let travel = 10_641;
    let settle = 53_204;
    for intervals in [
        &[][..],
        &[12_000, 12_000, 12_000],
        &[12_000, 18_000, 12_000],
    ] {
        let mut drive = start.clone();
        capture(&mut drive, |inputs| inputs.control = 0x74);
        for _ in 0..10 {
            drive.step_cck();
        }
        let mut elapsed = 0;
        for step in 0..=intervals.len() {
            capture(&mut drive, |inputs| inputs.control = 0x75); // Release STEP to start this movement.
            let duration = intervals.get(step).copied().unwrap_or(travel + settle);
            for tick in 1..=duration {
                drive.step_cck();
                elapsed += 1;
                assert_eq!(
                    drive.drive(0).cylinder as usize,
                    step + usize::from(tick >= travel)
                );
                assert!(drive.drive(0).is_ready());
                if tick < travel + settle {
                    assert!(drive.pins.read_data_high);
                }
                if step < intervals.len() && tick == duration - 10 {
                    capture(&mut drive, |inputs| inputs.control = 0x74);
                }
            }
        }
        assert_eq!(elapsed, intervals.iter().sum::<u32>() + travel + settle);
        assert!((0..40).any(|_| {
            drive.step_cck();
            !drive.pins.read_data_high
        }));
    }
}

#[test]
fn index_and_fractional_spindle_phase_continue_through_a_seek() {
    let standard = config::VideoStandard::Pal;
    let mut reference = ScheduledFloppy::new(standard);
    reference
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
    spin_to_index(&mut reference, standard);
    capture(&mut reference, |inputs| inputs.control = 0x75); // Inward direction, STEP released.
    let ticks_to_index = 5_000;
    for _ in 0..standard.color_clock_hz() / 5 - ticks_to_index {
        reference.step_cck();
    }
    let mut stepped = reference.clone();
    capture(&mut stepped, |inputs| inputs.control = 0x74);
    let index_width = (standard.color_clock_hz() * 4).div_ceil(1_000);
    for tick in 1..=64_000 {
        if tick == 11 {
            capture(&mut stepped, |inputs| inputs.control = 0x75);
        }
        reference.step_cck();
        stepped.step_cck();
        let inside_index = (ticks_to_index..ticks_to_index + index_width).contains(&tick);
        assert_eq!(!stepped.pins.index_high, inside_index);
        assert_eq!(stepped.pins.index_high, reference.pins.index_high);
        if tick == ticks_to_index {
            assert_eq!(stepped.drive(0).cylinder, 0, "INDEX starts during travel");
        }
        if tick == ticks_to_index + index_width {
            assert_eq!(stepped.drive(0).cylinder, 1, "INDEX ends after arrival");
        }
    }
    // Only cylinder and CHANGE should differ once settling is complete.
    assert_eq!(reference.drive(0).cylinder, 0);
    assert!(reference.drive(0).disk_change_flip_flop);
    reference.drive_mut(0).cylinder = 1;
    reference.drive_mut(0).disk_change_flip_flop = false;
    assert!(
        stepped.drive(0) == reference.drive(0),
        "seek changed the final spindle phase or medium"
    );
}

#[test]
fn side_and_write_recovery_delay_only_the_read_signal() {
    let standard = config::VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(nominal_disk().expect("assemble nominal test disk"));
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
