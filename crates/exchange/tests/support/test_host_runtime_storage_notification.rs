#![allow(clippy::unwrap_used, clippy::panic)]
use super::{MachineOwner, WorkerLoop, WorkerPorts};
use crate::host_commands::{FrontendEvent, ViewMode};
use crate::host_commands::{HostCommand, StorageFailure};
use crate::host_runtime::{queues, Frontend, Wake};
use crate::test_support::binary_fixture::LoadBinaryFixture;
use debugger::DebuggerSession;

fn worker(running: bool, code: &[u8]) -> (WorkerLoop, Frontend, WorkerPorts) {
    let mut session = DebuggerSession::new();
    let loaded = session.load_binary(0x1000, code, true);
    assert!(loaded.is_ok(), "Could not load the guest code: {loaded:?}");
    if running {
        session.toggle_run();
    }
    let owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
    let (front, ends) = queues(Wake::new(|_| {}));
    (WorkerLoop::new(owner), front, ends.ports)
}

fn failed_recording() -> StorageFailure {
    StorageFailure {
        drive: Some(0),
        medium: Some("Session disk.adf".into()),
        ..StorageFailure::unpublished("Publish disk recording", "The ADF refused the recording")
    }
}

#[test]
fn recording_failure_notifies_running_and_paused_owners_without_a_frame_or_reply() {
    for running in [false, true] {
        let (mut worker, mut frontend, ports) = worker(running, &[0x60, 0xfe]);
        worker.tick(&ports, 0.0, || 0.0);
        worker.tick(&ports, 0.0, || 0.0);
        let before = worker.owner.status();
        assert_eq!(before.running, running);
        drop(frontend.pictures.try_recv().unwrap());
        assert!(!worker.tick(&ports, 0.0, || 0.0).0);

        worker.owner.report_storage_failure(failed_recording());
        assert!(worker.tick(&ports, 0.0, || 0.0).0);
        assert!(!worker.tick(&ports, 0.0, || 0.0).0);
        assert!(frontend.pictures.try_recv().unwrap().is_none());
        let after = worker.owner.status();
        assert_eq!(after.cck, before.cck);
        assert_eq!(after.running, running);
        assert_eq!(after.generation, before.generation);

        worker.tick(&ports, 0.01, || 0.0);
        let mut reports = Vec::new();
        let mut accepted = before;
        while let Some(event) = frontend.events.try_recv().unwrap() {
            match event {
                FrontendEvent::StatusChanged(status) => accepted = status,
                FrontendEvent::StorageFailure(failure) => reports.push(failure),
                _ => panic!("No command was pending"),
            }
        }
        // Reading frees the single periodic sample. The next tick publishes newer counters.
        worker.tick(&ports, 0.01, || 0.0);
        while let Some(event) = frontend.events.try_recv().unwrap() {
            let FrontendEvent::StatusChanged(status) = event else {
                panic!("Unexpected owner event");
            };
            accepted = status;
        }
        assert_eq!(accepted.running, running);
        if running {
            assert!(accepted.cck > before.cck);
        } else {
            assert_eq!(accepted.cck, before.cck);
        }
        assert_eq!(reports, [failed_recording()]);
    }
}

#[test]
fn a_guest_reset_keeps_a_settled_report_until_the_gui_reads_it() {
    let (mut worker, mut frontend, ports) = worker(false, &[0x4e, 0x70, 0x60, 0xfe]);
    worker.tick(&ports, 0.0, || 0.0);
    let original = worker.owner.status();
    worker.owner.report_storage_failure(failed_recording());
    worker
        .owner
        .execute(original.request(1, HostCommand::Run))
        .value
        .unwrap();

    // Let the guest execute RESET before taking the settled recording report.
    for slice in 0..10 {
        worker.tick(&ports, f64::from(slice) * 0.01, || 0.0);
        if worker.owner.status().generation != original.generation {
            break;
        }
    }
    let mut latest = original;
    let mut reports = Vec::new();
    while let Some(event) = frontend.events.try_recv().unwrap() {
        match event {
            FrontendEvent::StatusChanged(status) => latest = status,
            FrontendEvent::StorageFailure(failure) => reports.push(failure),
            _ => panic!("No command was queued"),
        }
    }
    assert!(latest.generation > original.generation);
    assert!(latest.drive_reset_sequence > original.drive_reset_sequence);
    assert!(latest.running);
    assert!(latest.cck > original.cck);
    assert_eq!(reports, [failed_recording()]);
}

#[test]
fn full_reply_capacity_preserves_order_status_and_field_progress_with_delayed_receipt() {
    use crate::host_commands::{HostObservation, HOST_QUEUE_CAPACITY};
    let (mut worker, mut frontend, ports) = worker(true, &[0x60, 0xfe]);
    worker.tick(&ports, 0.0, || 0.0);
    let status = worker.owner.status();
    for index in 0..HOST_QUEUE_CAPACITY {
        frontend
            .commands
            .try_send(status.request(
                index as u64,
                HostCommand::Observe(HostObservation::Execution {
                    data_register: 0,
                    word_address: None,
                }),
            ))
            .unwrap();
    }
    worker.tick(&ports, 0.001, || 0.0);
    let pause_id = HOST_QUEUE_CAPACITY as u64;
    frontend
        .commands
        .try_send(status.request(pause_id, HostCommand::Pause))
        .unwrap();
    for tick in 2..180 {
        worker.tick(&ports, f64::from(tick) * 0.001, || 0.0);
    }
    // Admit the queued Pause at a partial field so its acknowledgement precedes
    // the independently reported field-boundary stop.
    let mut tick = 180;
    loop {
        let before = worker.owner.status();
        worker.tick(&ports, f64::from(tick) * 0.001, || 0.0);
        tick += 1;
        let after = worker.owner.status();
        if after.cck > before.cck && after.field_number == before.field_number {
            break;
        }
        assert!(tick < 260);
    }
    let busy = worker.owner.status();
    assert!(busy.running && !busy.pause_pending);
    assert!(busy.cck > status.cck && busy.field_number > status.field_number);
    assert_eq!(busy.publication, 2);
    let mut ids = Vec::new();
    let mut latest = 0;
    while let Some(event) = frontend.events.try_recv().unwrap() {
        match event {
            FrontendEvent::Reply(reply) => {
                assert!(reply.value.is_ok());
                ids.push(reply.id);
                break;
            }
            FrontendEvent::StatusChanged(info) => latest = info.cck,
            _ => panic!("Unexpected event before Pause admission"),
        }
    }
    assert_eq!(ids, [0]);
    for tick in tick..tick + 70 {
        worker.tick(&ports, f64::from(tick) * 0.001, || 0.0);
    }
    let stopped = worker.owner.status();
    assert!(!stopped.running && !stopped.pause_pending);
    let mut stopped_notice = None;
    while let Some(event) = frontend.events.try_recv().unwrap() {
        match event {
            FrontendEvent::Reply(reply) => {
                assert!(reply.value.is_ok());
                ids.push(reply.id);
                if reply.id == pause_id {
                    assert!(reply.status.running && reply.status.pause_pending);
                }
            }
            FrontendEvent::StatusChanged(info) => {
                assert!(info.cck >= latest);
                latest = info.cck;
                if !info.running {
                    stopped_notice = Some(info.cck);
                }
            }
            _ => panic!("Unexpected expiration or failure under full reply pressure"),
        }
    }
    assert_eq!(ids, (0..=pause_id).collect::<Vec<_>>());
    assert_eq!(stopped_notice, Some(stopped.cck));
}
