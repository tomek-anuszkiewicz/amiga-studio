//! Drive activity at exact owner steps, resets and manual restores.

#![allow(clippy::unwrap_used)]

use super::MachineOwner;
use crate::host_commands::{HostCommand, HostStatus, HostValue, StudioCommand, ViewMode};
use crate::host_video::VideoExchange;
use crate::test_support::drive_activity_fixture::DriveActivityFixture;

fn assert_df0_activity(status: HostStatus, expected: u64) {
    assert_eq!(
        status.drives.map(|drive| drive.activity_sequence),
        [expected, 0, 0, 0]
    );
}

#[test]
fn pending_cia_seek_counts_for_the_selected_drive_on_one_cck() {
    let session = DriveActivityFixture::PendingSeek.session().unwrap();
    let mut owner = MachineOwner::from_debugger(session, ViewMode::Developer);
    let initial = owner.status();
    assert_df0_activity(initial, 0);
    assert!(owner.machine.floppy.drive(0).selected);

    let seek = owner.execute(initial.request(1, HostCommand::Studio(StudioCommand::StepCck)));
    assert!(matches!(seek.value, Ok(HostValue::Done)));
    assert_eq!(seek.status.cck, initial.cck + 1);
    assert_eq!(seek.status.generation, initial.generation);
    assert_eq!(
        seek.status.drive_reset_sequence,
        initial.drive_reset_sequence
    );
    assert_eq!(owner.machine.floppy.pins.control_input, 0xf5);
    assert_df0_activity(seek.status, 1);
}

#[test]
fn guest_and_stepped_keyboard_resets_clear_activity_without_changing_generation() {
    for keyboard_reset in [false, true] {
        let fixture = if keyboard_reset {
            DriveActivityFixture::SeekBeforeKeyboardReset
        } else {
            DriveActivityFixture::SeekBeforeGuestReset
        };
        let session = fixture.session().unwrap();
        let mut owner = MachineOwner::from_debugger(session, ViewMode::Developer);
        let initial = owner.status();
        let seek = owner.execute(initial.request(1, HostCommand::Studio(StudioCommand::StepCck)));
        assert!(matches!(seek.value, Ok(HostValue::Done)));
        assert_eq!(seek.status.cck, initial.cck + 1);
        assert_eq!(
            seek.status.drive_reset_sequence,
            initial.drive_reset_sequence
        );
        assert_df0_activity(seek.status, 1);

        let mut status = seek.status;
        for id in 2..=4 {
            let step = if keyboard_reset {
                StudioCommand::StepCck
            } else {
                StudioCommand::StepInstruction
            };
            let reply = owner.execute(status.request(id, HostCommand::Studio(step)));
            assert!(matches!(reply.value, Ok(HostValue::Done)));
            status = reply.status;
            if status.drive_reset_sequence != initial.drive_reset_sequence {
                break;
            }
        }
        assert_ne!(
            status.drive_reset_sequence, initial.drive_reset_sequence,
            "{fixture:?}"
        );
        assert_eq!(status.generation, initial.generation);
        assert_df0_activity(status, 0);
    }
}

#[test]
fn selected_empty_drive_and_pending_deselection_leave_the_counter_idle() {
    let session = DriveActivityFixture::PendingDeselection.session().unwrap();
    let mut owner = MachineOwner::from_debugger(session, ViewMode::Developer);
    let initial = owner.status();
    assert_eq!(owner.machine.floppy.pins.control_input, 0x77);
    assert!(owner.machine.floppy.drive(0).selected);
    assert_df0_activity(initial, 0);

    let mut status = initial;
    for elapsed in 1..=2 {
        let stepped =
            owner.execute(status.request(elapsed, HostCommand::Studio(StudioCommand::StepCck)));
        assert!(matches!(stepped.value, Ok(HostValue::Done)));
        status = stepped.status;
        assert_eq!(status.cck, initial.cck + elapsed);
        assert_df0_activity(status, 0);
    }
    assert_eq!(owner.machine.floppy.pins.control_input, 0x7f);
    assert!(!owner.machine.floppy.drive(0).selected);

    let restored = owner.execute(status.request(
        3,
        HostCommand::RestorePlayer {
            media: Default::default(),
            json: DriveActivityFixture::SelectedEmpty.save().unwrap(),
            game_id: None,
            ports: status.ports,
            resume: false,
        },
    ));
    assert!(matches!(restored.value, Ok(HostValue::PlayerRestored(_))));
    assert_df0_activity(restored.status, 0);
    let drive = owner.machine.floppy.drive(0);
    assert!(drive.selected && drive.motor_on && !drive.disk_inserted);
}

#[test]
fn reset_and_manual_restore_clear_pending_activity_and_resume_head_travel_once() {
    for reset in [HostCommand::ResetWarm, HostCommand::Reset] {
        let mut source = DriveActivityFixture::PendingSeek.session().unwrap();
        source.machine.step_cck(); // An accepted seek has yet to reach the owner.
        let mut owner = MachineOwner::from_debugger(source, ViewMode::Developer);
        let status = owner.status();
        let reply = owner.execute(status.request(1, reset));
        reply.value.unwrap();
        assert_ne!(
            reply.status.drive_reset_sequence,
            status.drive_reset_sequence
        );
        let stepped = owner.execute(
            reply
                .status
                .request(2, HostCommand::Studio(StudioCommand::StepCck)),
        );
        stepped.value.unwrap();
        assert_df0_activity(stepped.status, 0);
    }

    for already_moving in [false, true] {
        let mut source = DriveActivityFixture::PendingSeek.session().unwrap();
        if already_moving {
            source.machine.step_cck();
        }
        let mut owner = MachineOwner::from_debugger(source, ViewMode::Developer);
        let saved = owner.execute(owner.status().request(1, HostCommand::QuickSave));
        saved.value.unwrap();
        let step = owner.execute(
            saved
                .status
                .request(2, HostCommand::Studio(StudioCommand::StepCck)),
        );
        step.value.unwrap();
        assert_df0_activity(step.status, 1);
        let loaded = owner.execute(step.status.request(
            3,
            HostCommand::QuickLoad {
                media: Default::default(),
                ports: step.status.ports,
            },
        ));
        loaded.value.unwrap();
        assert!(loaded.status.running);
        assert_ne!(
            loaded.status.drive_reset_sequence,
            step.status.drive_reset_sequence
        );
        assert_df0_activity(loaded.status, 0);

        let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
        owner.publish(&video).unwrap();
        for tick in 0..100 {
            owner.advance(f64::from(tick) / 1000.0, || 0.0);
            owner.publish(&video).unwrap();
            if owner.status().field_number != loaded.status.field_number {
                break;
            }
        }
        let completed = owner.status();
        assert_eq!(completed.field_number, loaded.status.field_number + 1);
        assert_df0_activity(completed, u64::from(!already_moving));
        assert_eq!(owner.machine.floppy.drive(0).cylinder, 1);
    }
}
