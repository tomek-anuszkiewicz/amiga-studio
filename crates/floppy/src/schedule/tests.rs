use super::*;

/// Compare every connector observation with the direct one-CCK drive model.
/// At each interruption, compare all saved mechanics, including fractional
/// motion that cannot be observed on a stationary connector.
#[test]
fn scheduled_drives_match_individual_ticks_across_motor_changes_and_reselection() {
    fn run(
        reference: &mut FloppyController,
        scheduled: &mut ScheduledFloppy,
        control: u8,
        ticks: u32,
    ) {
        scheduled.incoming_inputs().control = control;
        for tick in 1..=ticks {
            let controls = reference.control_states(control);
            let mut output = DriveOutputs::RELEASED;
            reference.pins.control_input = control;
            for (i, (drive, delivered)) in reference.drives.iter_mut().zip(controls).enumerate() {
                drive.apply_control(delivered);
                output.merge(drive.step_outputs(
                    &reference.connector.pins,
                    &mut reference.recording,
                    i,
                ));
            }
            reference.prev_ciab_prb = control;
            if output.has_media || reference.media_output_active {
                reference.pins.index_high = output.index_high;
                reference.pins.read_data_high = output.read_high;
            }
            reference.media_output_active = output.has_media;
            scheduled.step_cck();
            assert_eq!(
                scheduled.sample_ciaa_port_a_inputs(),
                output.sense,
                "sense at {tick}"
            );
            assert_eq!(scheduled.pins, reference.pins, "connector at {tick}");
        }
        assert_eq!(
            scheduled.with_track_storage(|_| ()),
            reference.with_track_storage(|_| ())
        );
    }

    for video in [config::VideoStandard::Pal, config::VideoStandard::Ntsc] {
        let mut reference = FloppyController::new(video);
        reference
            .set_connections([true, true, false, false])
            .unwrap();
        let mut scheduled = ScheduledFloppy::from_state(reference.clone(), 0);
        run(&mut reference, &mut scheduled, 0x7f, 101);
        run(&mut reference, &mut scheduled, 0x67, 3_991);
        // Both motors were selected while empty. Mounting starts their ramps.
        let adf = vec![0x35; crate::FORMATTED_DISK_BYTES];
        for index in 0..2 {
            assert!(reference.drives[index].insert_disk(&adf));
            assert!(scheduled.drive_mut(index).insert_disk(&adf));
        }
        run(&mut reference, &mut scheduled, 0x67, 3_911);
        run(
            &mut reference,
            &mut scheduled,
            0x7f,
            video.color_clock_hz() / 3,
        );
        // The second wait crosses nominal speed and the first INDEX.
        let mut resumed = scheduled.clone();
        run(
            &mut reference,
            &mut resumed,
            0x7f,
            video.color_clock_hz() / 2,
        );
        run(&mut reference, &mut resumed, 0x67, 3_077);
        run(&mut reference, &mut resumed, 0xff, 27);
        run(&mut reference, &mut resumed, 0xe7, 127);
        run(&mut reference, &mut resumed, 0x7f, 10_003);
        run(&mut reference, &mut resumed, 0x77, 1_799);
        // DF0 reverses partway through coast. Ejecting retains its motion,
        // while the deselected external drive finishes coasting to rest.
        reference.drives[0].eject_disk();
        resumed.drive_mut(0).eject_disk();
        run(
            &mut reference,
            &mut resumed,
            0x77,
            video.color_clock_hz() / 6,
        );
        assert!(reference.drives[0].insert_disk(&adf));
        assert!(resumed.drive_mut(0).insert_disk(&adf));
        run(&mut reference, &mut resumed, 0x77, 2_019);
        run(&mut reference, &mut resumed, 0xff, 1);
        run(&mut reference, &mut resumed, 0xe7, 1);
        run(
            &mut reference,
            &mut resumed,
            0xff,
            video.color_clock_hz() / 9,
        );
    }
}
