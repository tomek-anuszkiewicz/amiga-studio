use super::{MachineOwner, SharedHost, WorkerLoop};
use crate::host_commands::{HostCommand, StorageFailure};
use crate::host_video::VideoRead;
use crate::ViewMode;
use debugger::DebuggerSession;

fn worker(running: bool, code: &[u8]) -> (WorkerLoop, SharedHost) {
    let mut session = DebuggerSession::new();
    let loaded = session.load_binary(0x1000, code, true);
    assert!(loaded.is_ok(), "Could not load the guest code: {loaded:?}");
    if running {
        session.toggle_run();
    }
    let owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
    let shared = SharedHost::new(&owner);
    (WorkerLoop::new(owner), shared)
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
        let (mut worker, shared) = worker(running, &[0x60, 0xfe]);
        worker.tick(&shared, 0.0, || 0.0);
        worker.tick(&shared, 0.0, || 0.0);
        let before = worker.owner.status();
        assert_eq!(before.running, running);
        let _ = shared.video.try_consume(before.generation, |_, _| ());
        assert!(!worker.tick(&shared, 0.0, || 0.0).0);

        worker.owner.report_storage_failure(failed_recording());
        assert!(worker.tick(&shared, 0.0, || 0.0).0);
        assert!(!worker.tick(&shared, 0.0, || 0.0).0);
        assert!(matches!(
            shared
                .video
                .try_consume(before.generation, |_, _| ())
                .unwrap(),
            VideoRead::Pending
        ));
        let after = worker.owner.status();
        assert_eq!(after.cck, before.cck);
        assert_eq!(after.running, running);
        assert_eq!(after.generation, before.generation);

        worker.tick(&shared, 0.01, || 0.0);
        let mut mailbox = shared.mailboxes.try_lock().unwrap();
        assert!(mailbox.replies.is_empty());
        assert_eq!(mailbox.status.running, running);
        if running {
            assert!(mailbox.status.cck > before.cck);
        } else {
            assert_eq!(mailbox.status.cck, before.cck);
        }
        let reports = std::mem::take(&mut mailbox.storage_failures);
        assert!(reports.reports.iter().eq([&failed_recording()]));
        assert!(reports.exhausted.is_none());
    }
}

#[test]
fn a_guest_reset_keeps_a_settled_report_until_the_gui_reads_it() {
    let (mut worker, shared) = worker(false, &[0x4e, 0x70, 0x60, 0xfe]);
    worker.tick(&shared, 0.0, || 0.0);
    let original = worker.owner.status();
    worker.owner.report_storage_failure(failed_recording());
    worker
        .owner
        .execute(original.request(1, HostCommand::Run))
        .value
        .unwrap();

    // Let the guest execute RESET before taking the settled recording report.
    for slice in 0..10 {
        worker.tick(&shared, f64::from(slice) * 0.01, || 0.0);
        if worker.owner.status().generation != original.generation {
            break;
        }
    }
    let mailbox = shared.mailboxes.try_lock().unwrap();
    assert!(mailbox.status.generation > original.generation);
    assert!(mailbox.status.drive_reset_sequence > original.drive_reset_sequence);
    assert!(mailbox.status.running);
    assert!(mailbox.status.cck > original.cck);
    assert!(mailbox.replies.is_empty());
    assert!(mailbox
        .storage_failures
        .reports
        .iter()
        .eq([&failed_recording()]));
}
