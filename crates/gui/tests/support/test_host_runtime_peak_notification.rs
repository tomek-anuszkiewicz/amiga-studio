#![allow(clippy::unwrap_used)]

use super::Mailboxes;
use crate::host_commands::{HostCommand, HostObservation, HostStatus, HostValue};
use crate::host_owner::MachineOwner;
use crate::host_video::VideoExchange;
use crate::session::{FpsCommand, FpsObservation, FpsValue, PeakWorkload};
use crate::ViewMode;
use debugger::DebuggerSession;

fn mailboxes(status: HostStatus) -> Mailboxes {
    Mailboxes {
        commands: Default::default(),
        replies: Default::default(),
        status,
        storage_failures: Default::default(),
        input: Default::default(),
        keyboard_enabled: false,
        mouse_enabled: false,
        frontend_enabled: false,
        gamepad_enabled: false,
        mapping: Default::default(),
        gamepad_samples: Vec::new(),
        gamepad_recorder: None,
        input_generation: status.generation,
        input_barrier: None,
        gamepads_started_at: std::time::SystemTime::now(),
    }
}

#[test]
fn owner_notifies_the_gui_once_when_the_peak_result_becomes_available() {
    let mut session = DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session.toggle_run();
    let mut owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
    for (id, command) in [HostCommand::Faster, HostCommand::Faster]
        .into_iter()
        .enumerate()
    {
        owner
            .execute(owner.status().request(id as u64, command))
            .value
            .unwrap();
    }
    let started = owner.execute(owner.status().request(
        2,
        HostCommand::Fps(FpsCommand::StartPeak(PeakWorkload::MixedLoad)),
    ));
    assert!(matches!(
        started.value,
        Ok(HostValue::Fps(FpsValue::PeakStarted))
    ));
    assert!(!started.status.fps_peak_ready);

    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    let mut now = 0.0;
    // Let the owner reach the timing origin without any result request.
    for _ in 0..10 {
        owner.advance(now, || 0.0);
        owner.publish(&video).unwrap();
        now += 0.02;
    }
    let before = owner.status();
    assert!(before.field_number > started.status.field_number);
    assert!(!before.fps_peak_ready);

    // Hold back status publication until the owner has finished the trace and
    // independently published its ordinary image on the video exchange.
    let mut mailboxes = mailboxes(before);
    assert!(!mailboxes.publish_status(before, &mut owner));
    while !owner.status().fps_peak_ready {
        owner.advance(now, || 0.0);
        owner.publish(&video).unwrap();
        now += 1.0;
        assert!(now < 60.0);
    }
    assert!(!mailboxes.status.fps_peak_ready);
    assert!(mailboxes.publish_status(owner.status(), &mut owner));
    assert!(mailboxes.status.fps_peak_ready);
    assert!(!mailboxes.publish_status(owner.status(), &mut owner));
    let reply = owner.execute(mailboxes.status.request(
        3,
        HostCommand::Observe(HostObservation::Fps(FpsObservation::Peak)),
    ));
    assert!(matches!(
        reply.value,
        Ok(HostValue::Fps(FpsValue::Peak(Some(result))))
            if result.boundaries.first().is_some_and(|point| point.1 == 0)
                && result.boundaries.last().is_some_and(|point| point.1 >= 24_000_000_000)
    ));
}
