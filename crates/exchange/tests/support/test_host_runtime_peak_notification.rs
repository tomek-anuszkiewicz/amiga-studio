#![allow(clippy::unwrap_used)]

use super::{queues, Wake};
use crate::fps::{FpsCommand, FpsObservation, FpsValue, PeakWorkload};
use crate::host_commands::{FrontendEvent, HostCommand, HostObservation, HostValue, ViewMode};
use crate::host_owner::MachineOwner;
use crate::test_support::binary_fixture::LoadBinaryFixture;
use debugger::DebuggerSession;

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

    let (mut frontend, ends) = queues(Wake::new(|_| {}));
    let video = &ends.ports.pictures.0.video;
    let event_mailboxes = &ends.ports.events.0.mailboxes;
    let mut last_sent = None;
    let mut now = 0.0;
    // Let the owner reach the timing origin without any result request.
    for _ in 0..10 {
        owner.advance(now, || 0.0);
        owner.publish(video).unwrap();
        now += 0.02;
    }
    let before = owner.status();
    assert!(before.field_number > started.status.field_number);
    assert!(!before.fps_peak_ready);

    {
        let mut mailboxes = event_mailboxes.lock().unwrap();
        mailboxes.synchronize_input(before, None);
        assert!(mailboxes.send_status(&mut last_sent, before));
        assert!(!mailboxes.send_status(&mut last_sent, before));
    }
    assert!(matches!(
        frontend.events.try_recv().unwrap(),
        Some(FrontendEvent::StatusChanged(status)) if !status.fps_peak_ready
    ));
    // Let the owner finish the trace and publish pictures before sending another status.
    while !owner.status().fps_peak_ready {
        owner.advance(now, || 0.0);
        owner.publish(video).unwrap();
        now += 1.0;
        assert!(now < 60.0);
    }
    {
        let mut mailboxes = event_mailboxes.lock().unwrap();
        let ready = owner.status();
        assert!(!last_sent.unwrap().fps_peak_ready);
        mailboxes.synchronize_input(ready, None);
        assert!(mailboxes.send_status(&mut last_sent, ready));
        assert!(last_sent.unwrap().fps_peak_ready);
        assert!(!mailboxes.send_status(&mut last_sent, ready));
    }
    let event = frontend.events.try_recv().unwrap();
    let status = match event {
        Some(FrontendEvent::StatusChanged(status)) => Some(status),
        _ => None,
    }
    .unwrap();
    assert!(status.fps_peak_ready);
    assert!(frontend.events.try_recv().unwrap().is_none());

    let reply = owner.execute(status.request(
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
