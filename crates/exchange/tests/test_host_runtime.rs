//! End-to-end native queue ownership under rendering pressure.
#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

use exchange::commands::{
    FrontendEvent, HostCommand, HostObservation, HostReply, HostStatus, HostValue, RestoreMedia,
    StudioCommand, ViewMode,
};
use exchange::host_runtime::{CommandSender, EventReceiver, PictureReceiver};
use exchange::machine_config::DeviceKind;
use exchange::media::MachineSetup;
use exchange::video::PictureChoice;
use exchange::{Frontend, Lifecycle, Startup, Wake};
use std::time::{Duration, Instant};

struct Controls {
    commands: CommandSender,
    events: EventReceiver,
    status: HostStatus,
    next_id: u64,
    _worker: Lifecycle,
}

fn session() -> (Controls, PictureReceiver) {
    // Change COLOR00 at the top of each PAL field. The first field is red,
    // each subsequent one increases the low (blue) nibble by one.
    let mut rom = vec![0; 256 * 1024];
    rom[..4].copy_from_slice(&0x7f000_u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100_u32.to_be_bytes());
    let code: [u16; 20] = [
        0x702a, 0x343c, 0x0f00, 0x33c2, 0x00df, 0xf180, 0x3239, 0x00df, 0xf004, 0x0801, 0x0000,
        0x67f4, 0x3239, 0x00df, 0xf004, 0x0801, 0x0000, 0x66f4, 0x5242, 0x60de,
    ];
    for (bytes, word) in rom[0x100..].chunks_exact_mut(2).zip(code) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    let mut startup = Startup::default();
    startup.view = ViewMode::Developer;
    startup.boot = Some(MachineSetup {
        rom,
        config: Default::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, false, false, false],
        disks: Default::default(),
    });
    let status = startup.initial_status();
    let (
        Frontend {
            commands,
            input: _,
            events,
            pictures,
        },
        worker,
    ) = exchange::queues(Wake::new(|_| {}));
    let mut control = Controls {
        commands,
        events,
        status,
        next_id: 1,
        _worker: exchange::start(worker, startup).unwrap(),
    };
    control.until(|s| s.generation != 0);
    (control, pictures)
}

impl Controls {
    fn receive(&mut self) -> Option<HostReply> {
        match self.events.try_recv().unwrap()? {
            FrontendEvent::Reply(reply) => {
                if reply.status.revision >= self.status.revision {
                    self.status = reply.status;
                }
                Some(reply)
            }
            FrontendEvent::StatusChanged(status) | FrontendEvent::Shutdown(status) => {
                if status.revision >= self.status.revision {
                    self.status = status;
                }
                None
            }
            FrontendEvent::StorageFailure(failure) => {
                panic!("unexpected storage error: {failure:?}")
            }
            event @ (FrontendEvent::ReadMedia(_)
            | FrontendEvent::CompletedTrack(_)
            | FrontendEvent::MountAccepted(_)
            | FrontendEvent::MountRetired(_)
            | FrontendEvent::BindingRejected(_)
            | FrontendEvent::MediaClockWarning { .. }
            | FrontendEvent::ReadRestoreRom(_)) => panic!("unexpected media event: {event:?}"),
        }
    }

    fn send(&mut self, mut command: HostCommand) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let started = Instant::now();
        loop {
            match self.commands.try_send(self.status.request(id, command)) {
                Ok(()) => return id,
                Err(busy) => command = busy.0,
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "command ingress did not drain"
            );
            std::thread::yield_now();
        }
    }
    fn reply(&mut self, id: u64) -> HostReply {
        let started = Instant::now();
        loop {
            if let Some(reply) = self.receive() {
                assert_eq!(reply.id, id);
                assert!(reply.value.is_ok(), "{:?}", reply.value);
                return reply;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "missing reply {id}"
            );
            std::thread::yield_now();
        }
    }
    fn command(&mut self, cmd: HostCommand) -> HostReply {
        let id = self.send(cmd);
        self.reply(id)
    }
    fn until(&mut self, predicate: impl Fn(HostStatus) -> bool) {
        let started = Instant::now();
        while !predicate(self.status) {
            assert!(self.receive().is_none(), "unexpected reply");
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "no matching status: {:?}",
                self.status
            );
            std::thread::yield_now();
        }
    }
}

#[test]
fn held_and_unread_fields_preserve_their_own_rasters_while_commands_and_ccks_continue() {
    let (mut control, mut pictures) = session();
    assert!(pictures.try_recv().unwrap().is_none());
    control.command(HostCommand::Run);
    control.until(|s| s.publication >= 2);
    let first = pictures.try_recv().unwrap().unwrap();
    let first_cck = first.info.cck;
    assert!(first.info.complete);
    assert!(!first.info.interlaced);
    assert_eq!(first.info.generation, control.status.generation);
    assert_eq!(
        (first.info.width, first.info.height, first.info.row_stride),
        (720, 568, 720)
    );
    let first_odd = first.info.field_odd;
    let offset = 80 * first.info.row_stride + 80;
    assert_eq!(
        (
            first.info.field_number,
            first.info.publication,
            first.pixels()[offset]
        ),
        (1, 1, 0xffff0000)
    );
    control.until(|s| s.field_number >= 6);
    let observation = control.command(HostCommand::Observe(HostObservation::Execution {
        data_register: 0,
        word_address: None,
    }));
    assert!(observation.status.cck > first_cck);
    assert_eq!(observation.status.publication, 2);
    assert!(matches!(
        observation.value,
        Ok(HostValue::Execution {
            data_register: 42,
            ..
        })
    ));
    assert_eq!(first.pixels()[offset], 0xffff0000);
    let skipped = observation.status.field_number;
    drop(first);
    let second = pictures.try_recv().unwrap().unwrap();
    assert_eq!(
        (
            second.info.field_number,
            second.info.publication,
            second.pixels()[offset]
        ),
        (2, 2, 0xffff0011)
    );
    assert!(second.info.cck > first_cck);
    assert_eq!(
        (
            second.info.width,
            second.info.height,
            second.info.row_stride
        ),
        (720, 568, 720)
    );
    assert_eq!(second.info.generation, observation.status.generation);
    assert!(second.info.complete);
    assert!(!second.info.interlaced);
    assert_eq!(second.info.field_odd, first_odd);
    drop(second);
    control.until(|s| s.publication >= 3);
    let later = pictures.try_recv().unwrap().unwrap();
    assert_eq!(later.info.publication, 3);
    assert!(later.info.field_number > skipped);
    assert_eq!(
        later.pixels()[offset] & 0xff,
        ((later.info.field_number - 1) as u32 & 15) * 17
    );
}

#[test]
fn a_restore_waits_for_a_free_buffer_and_its_reply_authenticates_the_saved_raster() {
    let (mut control, mut pictures) = session();
    let saved = control
        .command(HostCommand::Studio(StudioCommand::StepCck))
        .status;
    assert_eq!(saved.cck, 1);
    control.command(HostCommand::QuickSave);
    let snapshot = control.command(HostCommand::CurrentPicture { cck: saved.cck });
    let pixels = loop {
        if let Some(frame) = pictures.try_recv().unwrap() {
            assert_eq!(frame.info.request_id, Some(snapshot.id));
            assert_eq!(frame.info.cck, saved.cck);
            assert!(!frame.info.complete);
            break frame.pixels().to_vec();
        }
        std::thread::yield_now();
    };
    control.command(HostCommand::Studio(StudioCommand::StepCck));
    let stopped = control.status;
    assert_eq!(stopped.cck, 2);
    let a = control.command(HostCommand::CurrentPicture { cck: stopped.cck });
    let held = loop {
        if let Some(frame) = pictures.try_recv().unwrap() {
            break frame;
        }
        std::thread::yield_now();
    };
    assert_eq!(held.info.request_id, Some(a.id));
    let b = control.command(HostCommand::CurrentPicture { cck: stopped.cck });
    control.until(|s| s.publication >= 3);
    let id = control.send(HostCommand::QuickLoad {
        media: RestoreMedia::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
    });
    assert_eq!(held.info.cck, 2);
    drop(held);
    let restored = control.reply(id);
    assert_eq!(restored.status.cck, saved.cck);
    assert!(restored.status.generation > saved.generation);
    let mut old = false;
    let current = pictures
        .try_select(|info| {
            if info.request_id == Some(b.id) {
                old = true;
                PictureChoice::Discard
            } else if info.request_id == Some(id) {
                PictureChoice::Accept
            } else {
                PictureChoice::Wait
            }
        })
        .unwrap()
        .unwrap();
    assert!(old);
    assert_eq!(current.info.generation, restored.status.generation);
    assert_eq!(current.info.cck, saved.cck);
    assert_eq!(current.pixels(), pixels);
}

#[test]
fn repeated_requests_at_one_stop_survive_a_speed_edit_and_release_without_another_command() {
    let (mut control, mut pictures) = session();
    let cck = control
        .command(HostCommand::Studio(StudioCommand::StepCck))
        .status
        .cck;
    let first = control.command(HostCommand::CurrentPicture { cck }).id;
    let held = loop {
        if let Some(frame) = pictures.try_recv().unwrap() {
            break frame;
        }
        std::thread::yield_now();
    };
    assert_eq!(held.info.request_id, Some(first));
    let expected = held.pixels().to_vec();
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(control.command(HostCommand::CurrentPicture { cck }).id);
    }
    let speed = control.command(HostCommand::Slower);
    assert_eq!(speed.status.cck, cck);
    assert_eq!(speed.status.publication, 2);
    drop(held);
    for id in ids {
        let start = Instant::now();
        loop {
            if let Some(frame) = pictures.try_recv().unwrap() {
                assert_eq!(frame.info.request_id, Some(id));
                assert_eq!(frame.info.cck, cck);
                assert_eq!(frame.pixels(), expected);
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no picture for accepted request {id}"
            );
            std::thread::yield_now();
        }
    }
}
