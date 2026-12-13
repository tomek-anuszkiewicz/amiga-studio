mod common;
use common::{capture, disk_with_tracks, next_index};
use floppy as drive;

use config::VideoStandard;
use floppy::{FloppyController, FloppyDrive, FloppyPins, ScheduledFloppy, Track};
use serde::Deserialize;

#[derive(Deserialize)]
struct Reference {
    pal: Vec<Segment>,
    ntsc: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    control: u8,
    ticks: u32,
    // Relative CCK, CIA-A sense, INDEX high, READ DATA high.
    changes: Vec<(u32, u8, bool, bool)>,
    state: FloppyController<FloppyDrive<()>>,
}

fn compare_segment(scheduled: &mut ScheduledFloppy, control: u8, ticks: u32, expected: Segment) {
    assert_eq!((control, ticks), (expected.control, expected.ticks));
    let mut changes = expected.changes.into_iter().peekable();
    let mut levels = changes.next().unwrap_or_default();
    assert_eq!(levels.0, 1, "initial connector levels");

    capture(scheduled, |inputs| inputs.control = control);
    for tick in 1..=ticks {
        if let Some(change) = changes.next_if(|change| change.0 == tick) {
            levels = change;
        }
        let (_, sense, index_high, read_data_high) = levels;
        scheduled.step_cck();
        assert_eq!(
            scheduled.sample_ciaa_port_a_inputs(),
            sense,
            "CIA-A sense for control {control:#04x} at segment CCK {tick}"
        );
        assert_eq!(
            scheduled.pins,
            FloppyPins {
                incoming: None,
                control_input: control,
                index_high,
                read_data_high,
                write_data_high: true,
                write_enable_high: true,
            },
            "connector for control {control:#04x} at segment CCK {tick}"
        );
    }
    assert!(changes.next().is_none(), "unconsumed connector changes");
    // Include saved motion and fractional carry even if neither affects a pin yet.
    assert_eq!(scheduled.with_track_storage(|_| ()), expected.state);
}

#[test]
fn scheduled_drives_match_individual_ticks_across_motor_changes_and_reselection() {
    // Recorded from the direct one-CCK drive model in
    // crates/floppy/src/schedule/tests.rs at c7512b67fc489a1d3fb2c53512545eb4e6a21765.
    // Keep the first connector levels and each later change within every segment.
    // The final snapshot in each segment omits track storage, as in the original comparison.
    let reference: Reference =
        serde_json::from_str(include_str!("fixtures/schedule_reference.json"))
            .expect("direct-tick floppy reference");
    for (video, segments) in [
        (VideoStandard::Pal, reference.pal),
        (VideoStandard::Ntsc, reference.ntsc),
    ] {
        let mut segments = segments.into_iter();
        let mut run = |scheduled: &mut ScheduledFloppy, control, ticks| {
            compare_segment(
                scheduled,
                control,
                ticks,
                segments.next().expect("next direct-tick segment"),
            );
        };
        let mut initial = FloppyController::new(video);
        initial.set_connections([true, true, false, false]).unwrap();
        let mut scheduled = ScheduledFloppy::from_state(initial, 0);
        run(&mut scheduled, 0x7f, 101);
        run(&mut scheduled, 0x67, 3_991);
        // Both motors were selected while empty. Mounting starts their ramps.
        // Both drives stay on cylinder 0, side 0. Mount the packed surface
        // prepared from the original ADF filled with $35 at c4b56858.
        let track = Track::from_packed_revolution(
            100_000,
            include_bytes!("fixtures/schedule_surface_0.bin").to_vec(),
        )
        .unwrap();
        for index in 0..2 {
            scheduled
                .drive_mut(index)
                .insert_disk(disk_with_tracks([track.clone()]).expect("assemble test disk"));
        }
        run(&mut scheduled, 0x67, 3_911);
        run(&mut scheduled, 0x7f, video.color_clock_hz() / 3);
        // The second wait crosses nominal speed and the first INDEX.
        let mut resumed = scheduled.clone();
        run(&mut resumed, 0x7f, video.color_clock_hz() / 2);
        run(&mut resumed, 0x67, 3_077);
        run(&mut resumed, 0xff, 27);
        run(&mut resumed, 0xe7, 127);
        run(&mut resumed, 0x7f, 10_003);
        run(&mut resumed, 0x77, 1_799);
        // DF0 reverses partway through coast. Ejecting retains its motion,
        // while the deselected external drive finishes coasting to rest.
        resumed.drive_mut(0).eject_disk();
        run(&mut resumed, 0x77, video.color_clock_hz() / 6);
        resumed
            .drive_mut(0)
            .insert_disk(disk_with_tracks([track]).expect("assemble test disk"));
        run(&mut resumed, 0x77, 2_019);
        run(&mut resumed, 0xff, 1);
        run(&mut resumed, 0xe7, 1);
        run(&mut resumed, 0xff, video.color_clock_hz() / 9);
        assert_eq!(segments.len(), 0, "unconsumed {video:?} reference segments");
    }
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
