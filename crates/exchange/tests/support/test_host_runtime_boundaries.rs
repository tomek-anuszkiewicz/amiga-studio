//! Synchronized worker boundaries for restore, storage and startup failure.
#![allow(clippy::unwrap_used, clippy::panic)]
use super::{
    FrontendEvent, HostCommand, HostEvent, HostReply, MachineOwner, WorkerLoop, WorkerPorts,
    HOST_QUEUE_CAPACITY,
};
use crate::commands::{
    CompletedTrack, DiskWriteFinished, HostObservation, HostValue, MediaPrepared, MediaReadKind,
    RestoreMedia, StorageFailure, ViewMode,
};
use crate::host_runtime::{queues, start, EventReceiver, HostRuntimeError, Startup, Wake};
use crate::machine_config::DeviceKind;
use crate::media::{DiskBindingId, PreparedDisk, PreparedTrack};
use crate::shared::queues::take_matching;
use crate::test_support::binary_fixture::LoadBinaryFixture;
use std::time::Duration;

// The fixture's unchanged pulses are at INDEX and seven cells before INDEX.
const PAL_TURN_CCKS: u32 = 709_379;
const PAL_SECTOR_CELLS: u32 = 101_339;
const FIXTURE_PULSE_BEFORE_INDEX: u32 = PAL_TURN_CCKS - 7 * PAL_TURN_CCKS / PAL_SECTOR_CELLS;

fn color_owner(color: u32, ccks: u64) -> MachineOwner {
    let mut session = debugger::DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session.machine.step_cycles(ccks);
    session
        .machine
        .memory_bus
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
fn restore_waits_for_tracks_prepared_for_the_saved_video_standard() {
    use crate::machine_config::VideoStandard;
    use crate::media::{DiskBinding, DiskSource, PreparedDisk, PreparedTrack};
    use machine_loop::floppy::TRACKS_PER_DISK;

    let mut saved = color_owner(0xff12_3456, 7);
    let source = DiskSource(17);
    let disk_id = "restore-disk".to_owned();
    let locator = "restore.adf".to_owned();
    let mut tracks = vec![PreparedTrack::Empty; TRACKS_PER_DISK];
    tracks[0] = PreparedTrack::Raw {
        bit_count: 7,
        packed_bits: vec![0x80],
    };
    let original = PreparedDisk {
        tracks,
        name: Some(locator.clone()),
    };
    let command = HostCommand::MountDisk {
        read_only: true,
        drive: 0,
        prepared: Some(original.clone()),
        disk_id: Some(disk_id.clone()),
        name: None,
        file: None,
    };
    saved
        .execute(saved.status().request(1, command))
        .value
        .unwrap();
    let saved_status = saved.status();
    let document = saved.capture_save().unwrap().to_json().unwrap();

    let outgoing = debugger::DebuggerSession::from_config(config::A500Config::standard_1mb(
        config::VideoStandard::Ntsc,
    ));
    let mut worker = WorkerLoop::new(MachineOwner::from_debugger(outgoing, ViewMode::Developer));
    let before = worker.owner.status();
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let shared = &ports.events.0;
    let command = HostCommand::RestorePlayer {
        show_game: false,
        json: document,
        media: RestoreMedia {
            disk_files: vec![(disk_id.clone(), source)],
            ..RestoreMedia::default()
        },
        game_id: None,
        ports: before.ports,
        resume: false,
    };
    front.commands.try_send(before.request(2, command)).unwrap();
    worker.tick(ports, 0.0, || 0.0);
    let events = take_matching(&mut shared.mailboxes.lock().unwrap().events, |event| {
        matches!(event, HostEvent::Frontend(FrontendEvent::ReadMedia(_)))
    });
    let [HostEvent::Frontend(FrontendEvent::ReadMedia(read))] = events.as_slice() else {
        panic!("Expected one request for the saved disk");
    };
    assert_eq!(
        (read.request, read.generation, read.drive),
        (2, before.generation, 0)
    );
    assert_eq!(read.video, VideoStandard::Pal);
    assert_eq!(read.disk_id, disk_id);
    assert!(matches!(
        &read.kind,
        MediaReadKind::Restore { locator: Some(saved_locator), candidates, .. }
            if saved_locator == &locator && candidates == &[(disk_id.clone(), source)]
    ));
    assert!(drain(&mut front.events).0.is_empty());

    let mut current = original;
    current.tracks[0] = PreparedTrack::Raw {
        bit_count: 9,
        packed_bits: vec![0x05, 0x80],
    };
    let prepared = |video, binding| {
        HostCommand::MediaPrepared(MediaPrepared {
            request: read.request,
            generation: read.generation,
            drive: read.drive,
            disk_id: read.disk_id.clone(),
            video,
            disk: Some(current.clone()),
            binding,
            selected_id: Some(disk_id.clone()),
            error: None,
        })
    };
    front
        .commands
        .try_send(before.request(2, prepared(VideoStandard::Ntsc, None)))
        .unwrap();
    worker.tick(ports, 0.001, || 0.0);
    assert!(drain(&mut front.events).0.is_empty());
    assert_eq!(worker.owner.status().generation, before.generation);
    assert_eq!(worker.owner.status().cck, before.cck);

    let binding = DiskBinding {
        id: DiskBindingId(9),
        source,
        physical_id: 17,
        writable: false,
        name: locator,
    };
    front
        .commands
        .try_send(before.request(2, prepared(read.video, Some(binding))))
        .unwrap();
    worker.tick(ports, 0.002, || 0.0);
    let mounts = take_matching(&mut shared.mailboxes.lock().unwrap().events, |event| {
        matches!(event, HostEvent::Frontend(FrontendEvent::MountAccepted(_)))
    });
    let [HostEvent::Frontend(FrontendEvent::MountAccepted(mount))] = mounts.as_slice() else {
        panic!("Expected the saved disk binding to mount");
    };
    assert_eq!(mount.binding, DiskBindingId(9));
    let (replies, _) = drain(&mut front.events);
    let [reply] = replies.as_slice() else {
        panic!("Expected one response to the completed restore");
    };
    assert!(matches!(reply.value, Ok(HostValue::PlayerRestored(_))));
    assert_eq!((reply.id, reply.status.cck), (2, saved_status.cck));
    assert!(reply.status.generation > before.generation);
    let observed = worker.owner.execute(reply.status.request(
        3,
        HostCommand::Observe(HostObservation::Drive {
            drive: 0,
            expected: Some(current),
        }),
    ));
    assert!(matches!(
        observed.value,
        Ok(HostValue::Drive {
            inserted: true,
            tracks_match: Some(true)
        })
    ));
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

fn impulses(track: &CompletedTrack) -> Vec<u32> {
    let count = track.bit_count();
    let turn = u64::from(track.turn_cck());
    let mut pulses: Vec<_> = (0..count)
        .filter(|&bit| track.packed_bits()[(bit / 8) as usize] & (0x80 >> (bit % 8)) != 0)
        .map(|bit| (((u64::from(bit) + 1) * turn).div_ceil(u64::from(count)) % turn) as u32)
        .chain(track.exceptional_positions().iter().copied())
        .collect();
    pulses.sort_unstable();
    pulses
}

fn acknowledge(track: &CompletedTrack) -> HostCommand {
    HostCommand::DiskWriteFinished(DiskWriteFinished {
        mount_id: track.mount_id(),
        binding: track.binding(),
        drive: track.drive(),
        sequence: track.sequence(),
        writable: Some(true),
        result: Ok(()),
    })
}

fn take_mailbox_tracks(ports: &WorkerPorts) -> Vec<CompletedTrack> {
    let mut boxes = ports.events.0.mailboxes.lock().unwrap();
    take_matching(&mut boxes.events, |event| {
        matches!(event, HostEvent::Frontend(FrontendEvent::CompletedTrack(_)))
    })
    .into_iter()
    .filter_map(|event| match event {
        HostEvent::Frontend(FrontendEvent::CompletedTrack(track)) => Some(track),
        _ => None,
    })
    .collect()
}

fn change_surfaces_a_b_a(owner: &mut MachineOwner) {
    let other_tracks = owner.pending_recording_tracks();
    owner.index_before_recording(0);
    // Both sides share the same spindle phase across the switches.
    owner.record_fixture_pulse(0, 0, 1..=12, 11);
    assert_eq!(owner.pending_recording_tracks(), other_tracks + 1);
    owner.close_fixture_gate(0, 1);
    owner.record_fixture_pulse(0, 1, 14..=18, 16);
    assert_eq!(owner.pending_recording_tracks(), other_tracks + 2);
    owner.close_fixture_gate(0, 0);
    owner.record_fixture_pulse(0, 0, 20..=24, 23);
    assert_eq!(owner.pending_recording_tracks(), other_tracks + 2);
}

fn assert_ordered_fixture_track(
    track: &CompletedTrack,
    mount_id: u64,
    sequence: u64,
    surface: usize,
    exceptions: &[u32],
) {
    assert_eq!(track.mount_id(), mount_id);
    assert_eq!(track.binding(), Some(DiskBindingId(1)));
    assert_eq!(track.sequence(), sequence);
    assert_eq!(
        (track.disk_id(), track.name()),
        ("source-id", "original.adf")
    );
    assert_eq!((track.drive(), track.surface()), (0, surface));
    assert_eq!(
        track.clock_hz(),
        config::VideoStandard::Pal.color_clock_hz()
    );
    assert_eq!(track.turn_cck(), PAL_TURN_CCKS);
    assert_eq!(track.bit_count(), PAL_SECTOR_CELLS);
    let mut expected = vec![0; PAL_SECTOR_CELLS.div_ceil(8) as usize];
    if surface == 0 {
        // The original pulse at bit 0 was erased; INDEX and its neighbor remain.
        for bit in [PAL_SECTOR_CELLS - 8, PAL_SECTOR_CELLS - 1] {
            expected[(bit / 8) as usize] |= 0x80 >> (bit % 8);
        }
    }
    assert_eq!(track.packed_bits(), expected);
    assert_eq!(track.exceptional_positions(), exceptions);
}

#[test]
fn field_end_enqueues_the_latest_complete_versions_of_both_changed_surfaces() {
    let mut owner = color_owner(0xff00_0000, 7);
    owner.mount_ordered_recording_fixture();
    change_surfaces_a_b_a(&mut owner);
    owner.close_fixture_gate(0, 0);
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let initial = worker.owner.status();
    front
        .commands
        .try_send(initial.request(1, HostCommand::Run))
        .unwrap();
    worker.tick(ports, 0.0, || 0.0);
    assert_eq!(worker.owner.status().field_number, initial.field_number);
    assert!(take_mailbox_tracks(ports).is_empty());
    assert_eq!(worker.owner.pending_recording_tracks(), 2);
    let mounts = take_matching(
        &mut ports.events.0.mailboxes.lock().unwrap().events,
        |event| matches!(event, HostEvent::Frontend(FrontendEvent::MountAccepted(_))),
    );
    let [HostEvent::Frontend(FrontendEvent::MountAccepted(mount))] = mounts.as_slice() else {
        panic!("Expected one accepted mount");
    };
    assert_eq!(
        (mount.drive, mount.disk_id.as_str(), mount.binding),
        (0, "source-id", DiskBindingId(1))
    );

    let save_id = 2;
    front
        .commands
        .try_send(initial.request(save_id, HostCommand::SaveSnapshot))
        .unwrap();
    worker.tick(ports, 0.001, || 0.0);
    assert_eq!(worker.owner.status().field_number, initial.field_number);
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(save_id)
    );
    assert!(take_mailbox_tracks(ports).is_empty());
    let mut tick = 1;
    let mut advance = |worker: &mut WorkerLoop| {
        tick += 1;
        worker.tick(ports, f64::from(tick) * 0.001, || 0.0);
    };
    for _ in 0..250 {
        advance(&mut worker);
        if worker.owner.status().field_number != initial.field_number {
            break;
        }
        assert!(take_mailbox_tracks(ports).is_empty());
    }
    assert_eq!(worker.owner.status().field_number, initial.field_number + 1);
    assert_eq!(worker.owner.pending_recording_tracks(), 0);
    let tracks = take_mailbox_tracks(ports);
    let [a, b] = tracks.as_slice() else {
        panic!("Expected exactly two latest tracks in the mailbox");
    };
    assert_ordered_fixture_track(a, mount.mount_id, 1, 0, &[11, 23]);
    assert_ordered_fixture_track(b, mount.mount_id, 2, 1, &[16]);
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(save_id)
    );

    for _ in 0..250 {
        advance(&mut worker);
        assert!(take_mailbox_tracks(ports).is_empty());
        if worker.owner.status().field_number > initial.field_number + 1 {
            break;
        }
    }
    assert_eq!(worker.owner.status().field_number, initial.field_number + 2);
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(save_id)
    );
    let live_before = worker.owner.live_recording_impulses(0);
    worker.owner.index_before_recording(0);
    worker.owner.record_fixture_pulse(0, 0, 1..=12, 10);
    worker.owner.close_fixture_gate(0, 0);
    assert_ne!(worker.owner.live_recording_impulses(0), live_before);
    assert_ordered_fixture_track(a, mount.mount_id, 1, 0, &[11, 23]);
    assert_ordered_fixture_track(b, mount.mount_id, 2, 1, &[16]);
}

#[test]
fn pause_collects_an_eligible_surface_and_leaves_the_reopened_surface_pending() {
    let mut owner = color_owner(0xff00_0000, 7);
    owner.mount_ordered_recording_fixture();
    change_surfaces_a_b_a(&mut owner);
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let initial = worker.owner.status();
    assert!(!initial.running && worker.owner.recording_gate_open());
    front
        .commands
        .try_send(initial.request(1, HostCommand::Pause))
        .unwrap();
    worker.tick(ports, 0.0, || 0.0);
    let [b] = take_mailbox_tracks(ports).try_into().unwrap();
    assert_ordered_fixture_track(&b, 1, 1, 1, &[16]);
    assert_eq!(worker.owner.pending_recording_tracks(), 1);
    assert!(worker.owner.recording_gate_open());
    assert_eq!(worker.owner.status().cck, initial.cck);
    assert_eq!(worker.owner.status().publication, initial.publication);
    front
        .commands
        .try_send(initial.request(2, HostCommand::Pause))
        .unwrap();
    worker.tick(ports, 0.001, || 0.0);
    assert_eq!(worker.owner.pending_recording_tracks(), 1);
    assert!(take_mailbox_tracks(ports).is_empty());
    worker.owner.record_fixture_pulse(0, 0, 25..=28, 27);
    worker.owner.close_fixture_gate(0, 0);
    front
        .commands
        .try_send(initial.request(3, HostCommand::Pause))
        .unwrap();
    worker.tick(ports, 0.002, || 0.0);
    let [a] = take_mailbox_tracks(ports).try_into().unwrap();
    assert_ordered_fixture_track(&a, b.mount_id(), 2, 0, &[11, 23, 27]);
    assert_eq!(worker.owner.pending_recording_tracks(), 0);
    assert_eq!(worker.owner.status().cck, initial.cck);
    worker.tick(ports, 0.003, || 0.0);
    assert!(take_mailbox_tracks(ports).is_empty());
}

fn replace_recording_disk(replace: bool) -> HostCommand {
    HostCommand::MountDisk {
        drive: 0,
        prepared: replace.then(|| {
            let mut tracks = vec![PreparedTrack::Empty; machine_loop::floppy::TRACKS_PER_DISK];
            tracks[0] = PreparedTrack::Raw {
                bit_count: 7,
                packed_bits: vec![0x80],
            };
            PreparedDisk { tracks, name: None }
        }),
        disk_id: replace.then(|| "replacement-id".into()),
        name: None,
        file: None,
        read_only: true,
    }
}

fn assert_replacement(owner: &MachineOwner, inserted: bool) {
    let drive = &owner.status().drives[0];
    assert_eq!(drive.inserted, inserted);
    assert!(drive.read_only && !drive.write_access && !drive.write_failed);
    if inserted {
        assert_eq!(
            owner.live_recording_impulses(0),
            [PAL_TURN_CCKS.div_ceil(7)]
        );
    }
}

#[test]
fn removing_a_mount_discards_its_live_changes_without_forcing_other_work_out() {
    for replace in [false, true] {
        let mut owner = color_owner(0xff00_0000, 7);
        owner.mount_ordered_recording_fixture();
        owner.mount_ordered_recording_drive(1);
        owner.index_before_recording(0);
        owner.record_fixture_pulse(0, 0, 1..=12, 9);
        owner.close_fixture_gate(0, 0);
        owner.collect_fixture_tracks();
        owner.index_before_recording(1);
        owner.record_fixture_pulse(1, 0, 1..=12, 11);
        owner.close_fixture_gate(1, 0);
        owner.collect_fixture_tracks();
        owner.close_fixture_gate(1, 1);
        owner.record_fixture_pulse(1, 1, 15..=18, 16);
        owner.close_fixture_gate(1, 1);
        change_surfaces_a_b_a(&mut owner);
        assert_eq!(owner.pending_recording_tracks(), 3);
        assert!(owner.recording_gate_open());
        let [outgoing, control] = owner.ready_fixture_tracks() else {
            panic!("Expected one ready track from each mount");
        };
        assert_ordered_fixture_track(outgoing, 1, 1, 0, &[9]);
        assert_eq!(control.drive(), 1);

        let mut worker = WorkerLoop::new(owner);
        let (mut front, ends) = queues(Wake::new(|_| {}));
        let ports = &ends.ports;
        let initial = worker.owner.status();
        front
            .commands
            .try_send(initial.request(1, replace_recording_disk(replace)))
            .unwrap();
        worker.tick(ports, 0.0, || 0.0);
        assert_replacement(&worker.owner, replace);
        assert_eq!(worker.owner.pending_recording_tracks(), 1);
        let [first] = take_mailbox_tracks(ports).try_into().unwrap();
        assert_eq!(
            (
                first.disk_id(),
                first.binding(),
                first.drive(),
                first.surface(),
                first.sequence()
            ),
            ("control-id", Some(DiskBindingId(2)), 1, 0, 1)
        );
        assert_eq!(first.exceptional_positions(), [11]);

        front
            .commands
            .try_send(initial.request(0, acknowledge(&first)))
            .unwrap();
        front
            .commands
            .try_send(initial.request(2, HostCommand::Pause))
            .unwrap();
        worker.tick(ports, 0.001, || 0.0);
        assert_eq!(worker.owner.pending_recording_tracks(), 0);
        let [second] = take_mailbox_tracks(ports).try_into().unwrap();
        assert_eq!(first.mount_id(), second.mount_id());
        assert_eq!(
            (
                second.disk_id(),
                second.binding(),
                second.drive(),
                second.surface(),
                second.sequence()
            ),
            ("control-id", Some(DiskBindingId(2)), 1, 1, 2)
        );
        assert_eq!(second.exceptional_positions(), [16]);
        front
            .commands
            .try_send(initial.request(0, acknowledge(&second)))
            .unwrap();
        front
            .commands
            .try_send(initial.request(3, HostCommand::Shutdown))
            .unwrap();
        worker.tick(ports, 0.002, || 0.0);
        assert!(worker.owner.status().shutdown);
        assert!(take_mailbox_tracks(ports).is_empty());
    }
}

#[test]
fn removing_a_mount_keeps_its_enqueued_prefix_and_discards_its_worker_suffix() {
    for replace in [false, true] {
        let mut owner = color_owner(0xff00_0000, 7);
        owner.mount_ordered_recording_fixture();
        owner.index_before_recording(0);
        owner.record_fixture_pulse(0, 0, 1..=12, 11);
        owner.close_fixture_gate(0, 0);
        owner.collect_fixture_tracks();
        let mut worker = WorkerLoop::new(owner);
        let (mut front, ends) = queues(Wake::new(|_| {}));
        let ports = &ends.ports;
        let initial = worker.owner.status();
        worker.tick(ports, 0.0, || 0.0);
        {
            let boxes = ports.events.0.mailboxes.lock().unwrap();
            let [track] = boxes
                .events
                .iter()
                .filter_map(|event| match event {
                    HostEvent::Frontend(FrontendEvent::CompletedTrack(track)) => Some(track),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            assert_ordered_fixture_track(track, 1, 1, 0, &[11]);
        }

        worker.owner.record_fixture_pulse(0, 0, 14..=24, 23);
        worker.owner.close_fixture_gate(0, 0);
        worker.owner.collect_fixture_tracks();
        let [second] = worker.owner.ready_fixture_tracks() else {
            panic!("Expected sequence 2 to remain inside the worker");
        };
        assert_ordered_fixture_track(second, 1, 2, 0, &[11, 23]);
        front
            .commands
            .try_send(initial.request(1, replace_recording_disk(replace)))
            .unwrap();
        worker.tick(ports, 0.001, || 0.0);
        assert_replacement(&worker.owner, replace);
        let [first] = take_mailbox_tracks(ports).try_into().unwrap();
        assert_ordered_fixture_track(&first, 1, 1, 0, &[11]);

        front
            .commands
            .try_send(initial.request(2, HostCommand::Shutdown))
            .unwrap();
        worker.tick(ports, 0.002, || 0.0);
        assert_eq!(
            worker.pending_request.as_ref().map(|request| request.id),
            Some(2)
        );
        assert!(!worker.owner.status().shutdown);
        assert!(take_mailbox_tracks(ports).is_empty());
        let stale = DiskWriteFinished {
            mount_id: first.mount_id(),
            binding: first.binding(),
            drive: first.drive(),
            sequence: first.sequence(),
            writable: Some(false),
            result: Err(StorageFailure::unpublished(
                "Write disk recording",
                "The original disk mount is no longer authorized",
            )),
        };
        front
            .commands
            .try_send(initial.request(0, HostCommand::DiskWriteFinished(stale)))
            .unwrap();
        worker.tick(ports, 0.003, || 0.0);
        assert!(worker.owner.status().shutdown);
        assert!(take_mailbox_tracks(ports).is_empty());
        assert_replacement(&worker.owner, replace);
        let failures = take_matching(
            &mut ports.events.0.mailboxes.lock().unwrap().events,
            |event| matches!(event, HostEvent::Frontend(FrontendEvent::StorageFailure(_))),
        );
        let [HostEvent::Frontend(FrontendEvent::StorageFailure(failure))] = failures.as_slice()
        else {
            panic!("Expected one storage failure for the enqueued old track");
        };
        assert_eq!(
            failure.cause,
            "The original disk mount is no longer authorized"
        );
    }
}

#[test]
fn successful_disk_completion_leaves_a_later_guest_recording_open() {
    use crate::test_support::indexed_sector_write;

    let (_, mut first_write) = indexed_sector_write(0, &[0x93; 512], 0);
    let (data, second_write) = indexed_sector_write(1, &[0x93; 512], 8192);
    first_write.truncate(first_write.len() - 2);
    first_write.extend([
        0x08, 0x39, 0x00, 0x01, 0x00, 0xdf, 0xf0, 0x1f, // BTST #1,$DFF01F (DSKBLK)
        0x67, 0xf6, // BEQ.S to BTST until Paula finishes the first DMA
        0x10, 0x39, 0x00, 0xbf, 0xdd, 0x00, // Clear CIA-B's INDEX latch
        0x08, 0x39, 0x00, 0x04, 0x00, 0xbf, 0xdd, 0x00, // BTST #4,$BFDD00 (INDEX)
        0x67, 0xf6, // Wait for the next turn before changing heads
    ]);
    let mut guest = vec![
        0x13, 0xfc, 0x00, 0xff, 0x00, 0xbf, 0xd3, 0x00, // Enable CIA-B port B outputs
        0x13, 0xfc, 0x00, 0x7f, 0x00, 0xbf, 0xd1,
        0x00, // Set motor level before selecting DF0
    ];
    guest.extend(first_write);
    guest.extend(second_write);
    let mut session = debugger::DebuggerSession::new();
    session.load_binary(0x2000, &data, false).unwrap();
    session.load_binary(0x10000, &guest, true).unwrap();
    let mut owner = MachineOwner::from_debugger(session, ViewMode::Developer);
    owner.mount_raw_recording_fixture();
    let untouched = owner.live_recording_impulses(1);
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let initial = worker.owner.status();
    front
        .commands
        .try_send(initial.request(1, HostCommand::Run))
        .unwrap();
    let mut tick = 0;
    let mut advance = |worker: &mut WorkerLoop| {
        tick += 1;
        worker.tick(ports, f64::from(tick) * 0.02, || 0.0);
        take_matching(
            &mut ports.events.0.mailboxes.lock().unwrap().events,
            |event| matches!(event, HostEvent::Frontend(FrontendEvent::CompletedTrack(_))),
        )
    };

    let first = (0..160)
        .find_map(|_| {
            let events = advance(&mut worker);
            if events.is_empty() {
                return None;
            }
            let [HostEvent::Frontend(FrontendEvent::CompletedTrack(track))]: [HostEvent; 1] =
                events.try_into().unwrap_or_else(|events: Vec<_>| {
                    panic!("Expected one initial recording, saw {}", events.len())
                })
            else {
                panic!("Expected an initial recording");
            };
            Some(track)
        })
        .expect("The guest should complete its first disk write");
    assert_eq!(
        (first.drive(), first.surface(), first.sequence()),
        (0, 0, 1)
    );
    assert_eq!(first.binding(), Some(DiskBindingId(1)));

    let partial = (0..96)
        .find_map(|_| {
            assert!(advance(&mut worker).is_empty());
            let pulses = worker.owner.live_recording_impulses(1);
            (worker.owner.recording_gate_open() && pulses != untouched).then_some(pulses)
        })
        .expect("The second guest write should change the track while its gate is open");
    let opened = worker.owner.status();
    assert!(opened.drives[0].write_access);
    front
        .commands
        .try_send(opened.request(0, acknowledge(&first)))
        .unwrap();

    let mut open_at_later_field = false;
    let mut finished = Vec::new();
    for _ in 0..64 {
        let events = advance(&mut worker);
        let status = worker.owner.status();
        assert!(status.drives[0].write_access);
        if worker.owner.recording_gate_open() {
            open_at_later_field |= status.field_number > opened.field_number;
            assert!(
                events.is_empty(),
                "Exchange published {} track(s) while the second write gate was still open",
                events.len()
            );
        } else if !events.is_empty() {
            finished = events;
            break;
        }
    }
    assert!(
        open_at_later_field,
        "The second write should remain open past a field boundary after acknowledgement"
    );
    let [HostEvent::Frontend(FrontendEvent::CompletedTrack(second))] = finished.as_slice() else {
        panic!("Expected one complete recording after the second write gate closed");
    };
    assert_eq!(
        (second.drive(), second.surface(), second.sequence()),
        (0, 1, 2)
    );
    assert_eq!(second.mount_id(), first.mount_id());
    assert_eq!(second.binding(), first.binding());
    let complete = impulses(second);
    assert!(
        complete != partial,
        "The write should continue after the acknowledgement"
    );
    assert!(
        complete == worker.owner.live_recording_impulses(1),
        "The completed track should contain every pulse from the live track at physical closure"
    );
}

#[test]
fn a_guest_extended_field_keeps_the_latest_changed_track_until_field_end() {
    use machine_loop::emulator_loop::MAX_FRAME_SLICE_CCK;

    let mut session = debugger::DebuggerSession::new();
    session
        .load_binary(
            0x1000,
            &[
                0x30, 0x3c, 0x4e, 0x1f, // MOVE.W #19999,D0
                0x33, 0xfc, 0x00, 0x00, 0x00, 0xdf, 0xf0, 0x2c, // MOVE.W #0,$DFF02C
                0x51, 0xc8, 0xff, 0xf6, // DBRA D0 to MOVE.W #0,$DFF02C
                0x60, 0xfe, // BRA.S to the same instruction, letting the beam advance
            ],
            true,
        )
        .unwrap();
    let mut owner = MachineOwner::from_debugger(session, ViewMode::ScreenOnly);
    owner.mount_ordered_recording_fixture();
    owner.close_two_ordered_recordings();
    assert_eq!(owner.pending_recording_tracks(), 1);
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let initial = worker.owner.status();
    front
        .commands
        .try_send(initial.request(1, HostCommand::Run))
        .unwrap();

    let mut events = Vec::new();
    let mut observed_extended_field = false;
    let limit = MAX_FRAME_SLICE_CCK as u64;
    for tick in 1..=64 {
        worker.tick(ports, f64::from(tick) * 0.02, || 0.0);
        let status = worker.owner.status();
        assert!(status.running);
        let delivered = take_matching(
            &mut ports.events.0.mailboxes.lock().unwrap().events,
            |event| matches!(event, HostEvent::Frontend(FrontendEvent::CompletedTrack(_))),
        );
        if status.field_number == initial.field_number {
            assert!(delivered.is_empty());
            assert_eq!(worker.owner.pending_recording_tracks(), 1);
            observed_extended_field |= status.cck - initial.cck >= 2 * limit;
        } else if status.field_number == initial.field_number + 1 {
            assert_eq!(worker.owner.pending_recording_tracks(), 0);
            events.extend(delivered);
        } else {
            assert!(delivered.is_empty());
            break;
        }
    }
    assert!(observed_extended_field);
    assert!(worker.owner.status().field_number >= initial.field_number + 2);
    let [HostEvent::Frontend(FrontendEvent::CompletedTrack(track))] = events.as_slice() else {
        panic!("Expected one complete track at the first finished field");
    };
    assert_ordered_fixture_track(track, 1, 1, 0, &[11, 23]);
    assert_eq!(impulses(track), [0, 11, 23, FIXTURE_PULSE_BEFORE_INDEX]);
}

#[test]
fn a_dependent_save_keeps_reply_order_while_pause_and_its_picture_finish_before_storage() {
    let mut owner = color_owner(0xff00_0000, 7);
    owner.mount_ordered_recording_fixture();
    let mut worker = WorkerLoop::new(owner);
    let (mut front, ends) = queues(Wake::new(|_| {}));
    let ports = &ends.ports;
    let shared = &ports.events.0;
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
    let mounts = take_matching(&mut shared.mailboxes.lock().unwrap().events, |event| {
        matches!(event, HostEvent::Frontend(FrontendEvent::MountAccepted(_)))
    });
    let [HostEvent::Frontend(FrontendEvent::MountAccepted(mount))] = mounts.as_slice() else {
        panic!("Expected one accepted mount");
    };
    assert_eq!(mount.drive, 0);
    assert_eq!(mount.disk_id, "source-id");
    assert_eq!(mount.binding, DiskBindingId(1));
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

    // Close writes on two live tracks with both pictures and all
    // correlated reply slots occupied. The firmware continues to the real field boundary.
    let before = worker.owner.status();
    change_surfaces_a_b_a(&mut worker.owner);
    worker.owner.close_fixture_gate(0, 0);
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
    let tracks = {
        let mut messages = shared.mailboxes.lock().unwrap();
        assert_eq!(messages.outstanding_replies, HOST_QUEUE_CAPACITY);
        take_matching(&mut messages.events, |event| {
            matches!(event, HostEvent::Frontend(FrontendEvent::CompletedTrack(_)))
        })
    };
    let [HostEvent::Frontend(FrontendEvent::CompletedTrack(first)), HostEvent::Frontend(FrontendEvent::CompletedTrack(second))] =
        tracks.as_slice()
    else {
        panic!("Expected exactly two recording events");
    };
    assert_ordered_fixture_track(first, mount.mount_id, 1, 0, &[11, 23]);
    assert_ordered_fixture_track(second, mount.mount_id, 2, 1, &[16]);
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
    front
        .commands
        .try_send(stopped.request(0, acknowledge(first)))
        .unwrap();
    advance(&mut worker);
    assert!(drain(&mut front.events).0.is_empty());
    assert_eq!(
        worker.pending_request.as_ref().map(|request| request.id),
        Some(save_id)
    );
    front
        .commands
        .try_send(stopped.request(0, acknowledge(second)))
        .unwrap();
    advance(&mut worker);

    let reads = take_matching(&mut shared.mailboxes.lock().unwrap().events, |event| {
        matches!(event, HostEvent::Frontend(FrontendEvent::ReadMedia(_)))
    });
    let [HostEvent::Frontend(FrontendEvent::ReadMedia(read))] = reads.as_slice() else {
        panic!("Expected source verification after both writes settle");
    };
    assert_eq!(read.request, save_id);
    assert_eq!(read.generation, stopped.generation);
    assert!(matches!(read.kind, MediaReadKind::Capture { binding } if binding == mount.binding));
    front
        .commands
        .try_send(stopped.request(
            save_id,
            HostCommand::MediaPrepared(MediaPrepared {
                request: read.request,
                generation: read.generation,
                drive: read.drive,
                disk_id: read.disk_id.clone(),
                video: read.video,
                disk: None,
                binding: None,
                selected_id: None,
                error: None,
            }),
        ))
        .unwrap();
    advance(&mut worker);
    let (replies, _) = drain(&mut front.events);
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
}
