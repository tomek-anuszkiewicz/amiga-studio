//! Synchronized worker boundaries for restore, storage and startup failure.
#![allow(clippy::unwrap_used, clippy::panic)]
use super::{
    FrontendEvent, HostCommand, HostEvent, HostReply, MachineOwner, WorkerLoop, HOST_QUEUE_CAPACITY,
};
use crate::commands::{HostObservation, HostValue, RestoreMedia, ViewMode};
use crate::host_runtime::{queues, start, EventReceiver, HostRuntimeError, Startup, Wake};
use crate::machine_config::DeviceKind;
use crate::test_support::binary_fixture::LoadBinaryFixture;
use std::time::{Duration, Instant};

fn color_owner(color: u32, ccks: u64) -> MachineOwner {
    let mut session = debugger::DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session.machine.step_cycles(ccks);
    session
        .machine
        .denise
        .frame_builder
        .frame_buffer_mut()
        .fill(color);
    MachineOwner::from_debugger(session, ViewMode::Developer)
}

fn drain(events: &mut EventReceiver) -> (Vec<HostReply>, Vec<crate::commands::HostStatus>) {
    let mut replies = Vec::new();
    let mut statuses = Vec::new();
    while let Some(event) = events.try_recv().unwrap() {
        match event {
            FrontendEvent::Reply(reply) => replies.push(reply),
            FrontendEvent::StatusChanged(status) => statuses.push(status),
            other => panic!("Unexpected event {other:?}"),
        }
    }
    (replies, statuses)
}

#[test]
fn the_worker_defers_a_restore_until_a_reserved_picture_is_released() {
    const SAVED: u32 = 0xff12_3456;
    const OUTGOING: u32 = 0xff98_7654;
    let saved = color_owner(SAVED, 7);
    let saved_cck = saved.status().cck;
    assert_eq!(saved_cck, 7);
    let json = saved.capture_save().unwrap().to_json().unwrap();
    let mut worker = WorkerLoop::new(color_owner(OUTGOING, 19));
    let old = worker.owner.status();
    assert_eq!(old.cck, 19);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    for id in 1..=2 {
        front
            .commands
            .try_send(old.request(id, HostCommand::CurrentPicture { cck: old.cck }))
            .unwrap();
        worker.tick(ports, 0.0, || 0.0);
    }
    assert_eq!(
        drain(&mut front.events)
            .0
            .iter()
            .map(|reply| reply.id)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    let held = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(held.info.request_id, Some(1));
    let restore = HostCommand::RestorePlayer {
        show_game: false,
        json,
        media: RestoreMedia::default(),
        game_id: None,
        ports: old.ports,
        resume: true,
    };
    front.commands.try_send(old.request(3, restore)).unwrap();
    worker.tick(ports, 0.0, || 0.0);
    assert_eq!(worker.owner.status().generation, old.generation);
    assert_eq!(worker.owner.status().cck, old.cck);
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(3)
    );
    assert!(drain(&mut front.events).0.is_empty());
    assert!(held.pixels().iter().all(|pixel| *pixel == OUTGOING));
    drop(held);

    worker.tick(ports, 0.001, || 0.0);
    let (replies, _) = drain(&mut front.events);
    assert_eq!(replies.len(), 1);
    let reply = &replies[0];
    assert!(reply.value.is_ok(), "{:?}", reply.value);
    assert_eq!((reply.id, reply.status.cck), (3, saved_cck));
    assert!(reply.status.running && reply.status.generation > old.generation);
    let older = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(
        (older.info.request_id, older.info.generation),
        (Some(2), old.generation)
    );
    assert!(older.pixels().iter().all(|pixel| *pixel == OUTGOING));
    drop(older);
    let current = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(
        (
            current.info.request_id,
            current.info.generation,
            current.info.cck
        ),
        (Some(3), reply.status.generation, saved_cck)
    );
    assert_eq!(current.info.view_epoch, reply.status.view_epoch);
    assert!(!current.info.complete);
    assert!(current.pixels().iter().all(|pixel| *pixel == SAVED));
}

#[test]
fn invalid_typed_boot_wakes_the_frontend_with_the_original_startup_error() {
    let (notice, wakes) = std::sync::mpsc::channel();
    let (mut front, ends) = queues(Wake::new(move |delay| {
        notice.send(delay).unwrap();
    }));
    let startup = Startup {
        boot: Some(crate::media::MachineSetup {
            config: Default::default(),
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            rom: vec![0; 256 * 1024],
            drives: [false; 4],
            disks: Default::default(),
        }),
        ..Startup::default()
    };
    let worker = start(ends, startup).unwrap();
    assert_eq!(
        wakes.recv_timeout(Duration::from_secs(10)).unwrap(),
        Duration::ZERO
    );
    let expected = HostRuntimeError::Fatal("The internal DF0 drive must remain connected".into());
    assert_eq!(worker.error(), Some(expected.clone()));
    assert_eq!(front.events.try_recv().unwrap_err(), expected);
    assert!(front.pictures.try_recv().unwrap().is_none());
    assert!(front
        .events
        .shared
        .mailboxes
        .lock()
        .unwrap()
        .events
        .is_empty());
    drop(worker);
    assert!(wakes.try_recv().is_err());
}

fn wait_for_attempt(started: &async_channel::Receiver<()>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while started.try_recv().is_err() {
        assert!(
            Instant::now() < deadline,
            "The next storage attempt did not start"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_dependent_save_keeps_reply_order_while_pause_and_its_picture_finish_before_storage() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.adf");
    let (owner, original) = MachineOwner::prepare_ordered_track_fixture(&path);
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let shared = &ports.events.0;
    let mut storage = crate::host::media::DiskWriteService::default();
    let mut tick = 0_u32;
    let mut advance = |worker: &mut WorkerLoop| {
        tick += 1;
        worker.tick(ports, f64::from(tick) * 0.001, || 0.0);
    };
    let initial = worker.owner.status();
    front
        .commands
        .try_send(initial.request(1, HostCommand::Run))
        .unwrap();
    for _ in 0..250 {
        advance(&mut worker);
        if worker.owner.status().publication >= 2 {
            break;
        }
    }
    assert_eq!(worker.owner.status().publication, 2);
    let held = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(held.info.publication, 1);
    let (replies, _) = drain(&mut front.events);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].id, 1);
    for id in 0..HOST_QUEUE_CAPACITY {
        front
            .commands
            .try_send(initial.request(
                id as u64 + 2,
                HostCommand::Observe(HostObservation::Input { key: None }),
            ))
            .unwrap();
    }
    advance(&mut worker);
    assert_eq!(
        shared.mailboxes.lock().unwrap().outstanding_replies,
        HOST_QUEUE_CAPACITY
    );

    // Physically close two writes on the same live track with both pictures and all
    // correlated reply slots occupied. The firmware continues to the real field boundary.
    let (attempts, started) = async_channel::unbounded();
    let (release, gate) = async_channel::bounded(1);
    let before = worker.owner.status();
    let (first, second) = worker
        .owner
        .close_two_test_writes(&original, Some((attempts, gate)));
    for _ in 0..250 {
        advance(&mut worker);
        if worker.owner.status().field_number > before.field_number {
            break;
        }
    }
    let progressed = worker.owner.status();
    assert!(
        progressed.running
            && progressed.cck > before.cck
            && progressed.field_number > before.field_number
    );
    assert_eq!(progressed.publication, 2);
    {
        let messages = shared.mailboxes.lock().unwrap();
        assert_eq!(messages.outstanding_replies, HOST_QUEUE_CAPACITY);
        let tracks: Vec<_> = messages
            .events
            .iter()
            .filter_map(|event| match event {
                HostEvent::ClosedTrack(track) => {
                    Some((track.disk_id(), track.surface(), track.sequence()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(tracks, [("source-id", 0, 1), ("source-id", 0, 2)]);
    }
    crate::host::disk_dispatch::dispatch_tracks(shared, &mut storage);
    wait_for_attempt(&started);
    // Change the guest background while the held and queued pictures still show
    // the outgoing color. Complete two fields to replace every visible scanline.
    const STOPPED_COLOR: u32 = 0xff33_6699;
    worker.owner.set_test_background_color(0x369);
    for _ in 0..250 {
        advance(&mut worker);
        if worker.owner.status().field_number >= progressed.field_number + 2 {
            break;
        }
    }
    assert!(worker.owner.status().field_number >= progressed.field_number + 2);
    assert_ne!(held.pixels()[80 * held.info.row_stride + 80], STOPPED_COLOR);

    let (replies, _) = drain(&mut front.events);
    assert_eq!(
        replies.iter().map(|reply| reply.id).collect::<Vec<_>>(),
        (2..2 + HOST_QUEUE_CAPACITY as u64).collect::<Vec<_>>()
    );
    assert!(replies.iter().all(|reply| reply.value.is_ok()));

    let save_id = 100;
    front
        .commands
        .try_send(progressed.request(save_id, HostCommand::SaveSnapshot))
        .unwrap();
    advance(&mut worker);
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(save_id)
    );
    let speed_id = 101;
    let clock_id = 102;
    let pause_id = 103;
    front
        .commands
        .try_send(progressed.request(speed_id, HostCommand::Faster))
        .unwrap();
    front
        .commands
        .try_send(progressed.request(clock_id, HostCommand::SupplyUtc(123_456)))
        .unwrap();
    front
        .commands
        .try_send(progressed.request(pause_id, HostCommand::Pause))
        .unwrap();
    let mut stopped_notice = None;
    for _ in 0..250 {
        advance(&mut worker);
        let (replies, statuses) = drain(&mut front.events);
        assert!(
            replies.is_empty(),
            "Save still depends on the first storage attempt"
        );
        stopped_notice = statuses
            .into_iter()
            .find(|notice| !notice.running && !notice.pause_pending);
        if stopped_notice.is_some() {
            break;
        }
    }
    let stopped = stopped_notice.expect("Pause must reach the field boundary with storage held");
    assert_eq!(stopped.speed, progressed.speed);
    let picture_id = 104;
    front
        .commands
        .try_send(stopped.request(picture_id, HostCommand::CurrentPicture { cck: stopped.cck }))
        .unwrap();
    advance(&mut worker);
    assert!(drain(&mut front.events).0.is_empty());
    assert_eq!(worker.owner.status().publication, 2);
    drop(held);
    advance(&mut worker);
    assert!(drain(&mut front.events).0.is_empty());
    let old = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(old.info.publication, 2);
    assert_ne!(old.pixels()[80 * old.info.row_stride + 80], STOPPED_COLOR);
    drop(old);
    let picture = front.pictures.try_recv().unwrap().unwrap();
    assert_eq!(
        (
            picture.info.request_id,
            picture.info.generation,
            picture.info.view_epoch,
            picture.info.cck
        ),
        (
            Some(picture_id),
            stopped.generation,
            stopped.view_epoch,
            stopped.cck
        )
    );
    assert_eq!(picture.info.field_number, stopped.field_number);
    assert_eq!(
        picture.pixels()[80 * picture.info.row_stride + 80],
        STOPPED_COLOR
    );
    assert_eq!(
        picture.pixels().len(),
        picture.info.row_stride * picture.info.height
    );
    drop(picture);
    assert_eq!(worker.owner.status().cck, stopped.cck);
    assert!(std::fs::read(&path).unwrap() == original);
    release.send_blocking(()).unwrap();
    wait_for_attempt(&started);
    assert!(std::fs::read(&path).unwrap() == first);
    advance(&mut worker);
    assert!(drain(&mut front.events).0.is_empty());
    release.send_blocking(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut replies = Vec::new();
    while replies.len() < 5 {
        advance(&mut worker);
        replies.extend(drain(&mut front.events).0);
        assert!(
            Instant::now() < deadline,
            "Missing correlated replies after storage completed"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        replies.iter().map(|reply| reply.id).collect::<Vec<_>>(),
        [save_id, speed_id, clock_id, pause_id, picture_id]
    );
    assert!(
        matches!(replies[0].value, Ok(HostValue::Snapshot(_))),
        "{:?}",
        replies[0].value.as_ref().err()
    );
    assert_eq!(replies[0].status.cck, stopped.cck);
    assert_eq!(replies[1].status.speed, stopped.speed * 2.0);
    assert!(replies[1..].iter().all(|reply| reply.value.is_ok()));
    assert_eq!(worker.owner.status().cck, stopped.cck);
    assert!(std::fs::read(&path).unwrap() == second);
}
