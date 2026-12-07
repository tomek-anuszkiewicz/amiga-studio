mod common;

use common::{capture, nominal_disk, spin_to_index};
use drive::ScheduledFloppy;
use floppy as drive;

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
