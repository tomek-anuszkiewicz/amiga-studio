#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use debugger::DebuggerSession;
use gui::host_commands::{HostCommand, HostRequest, HostValue};
use gui::host_owner::MachineOwner;
use gui::host_video::VideoExchange;
use save_state::launch::DeviceKind;
use save_state::{MediaSources, SaveState};

fn execute(owner: &mut MachineOwner, command: HostCommand) -> HostValue {
    owner
        .execute(HostRequest {
            id: 1,
            generation: owner.status().generation,
            view_epoch: 0,
            command,
        })
        .value
        .unwrap()
}
struct Captured {
    file: SaveState,
    state: Box<machine_loop::A500State>,
}

fn capture(owner: &mut MachineOwner, sources: &MediaSources) -> Captured {
    let HostValue::Snapshot(json) = execute(owner, HostCommand::SaveSnapshot) else {
        panic!("snapshot");
    };
    let file = SaveState::from_json(&json).unwrap();
    let state = file.clone().restore(sources).unwrap();
    Captured { file, state }
}

fn acknowledge(session: &mut DebuggerSession) {
    assert!(session.machine.cia_a.set_cra(0x40));
    session.machine.step_cycles(330);
    assert!(session.machine.cia_a.set_cra(0));
    session.machine.step_cycles(10);
}
fn receive(session: &mut DebuggerSession) -> u8 {
    for _ in 0..4000 {
        session.machine.step_cck();
        if session.machine.cia_a.icr_debug() & 8 != 0 {
            session.machine.cia_a.icr();
            let byte = session.machine.cia_a.sdr();
            session.machine.step_cycles(100);
            return byte;
        }
    }
    panic!("keyboard byte timed out");
}
fn keyboard_guest() -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::new());
    session.machine.cpu.state.set_stopped(true);
    assert!(session.machine.cia_a.set_icr(0x88));
    session.machine.step_cycles(400);
    acknowledge(&mut session);
    for expected in [0x04, 0x02] {
        assert_eq!(receive(&mut session), expected);
        acknowledge(&mut session);
    }
    // Poll ICR, store SDR bytes through (A0)+, acknowledge via CRA, and repeat.
    // All reads and acknowledgments below are executed by the emulated CPU.
    let mut code = vec![
        0x20, 0x7c, 0x00, 0xc0, 0x10, 0x00, // MOVEA.L #$C01000,A0
        0x08, 0x39, 0x00, 0x03, 0x00, 0xbf, 0xed, 0x01, // BTST #3,$BFED01
        0x67, 0xf6, // BEQ poll
        0x10, 0xf9, 0x00, 0xbf, 0xec, 0x01, // MOVE.B $BFEC01,(A0)+
        0x13, 0xfc, 0x00, 0x40, 0x00, 0xbf, 0xee, 0x01, // MOVE.B #$40,$BFEE01
        0x30, 0x3c, 0x00, 0x64, // MOVE.W #100,D0
        0x51, 0xc8, 0xff, 0xfe, // DBRA D0,delay (more than 85 us)
        0x13, 0xfc, 0x00, 0x00, 0x00, 0xbf, 0xee, 0x01, // MOVE.B #0,$BFEE01
    ];
    let displacement = 6i16 - (code.len() as i16 + 2);
    code.extend([0x60, 0x00]);
    code.extend(displacement.to_be_bytes());
    session.load_binary(0xc00000, &code, true).unwrap();
    session.machine.cpu.state.set_stopped(false);

    session
}

fn advance_until_received(guest: &mut DebuggerSession, address: u32, expected: u8, max_cck: u64) {
    for _ in 0..max_cck {
        guest.machine.step_cck();
        if guest.machine.physical_memory.read_byte_debug(address) == expected {
            return;
        }
    }
    let actual = guest.machine.physical_memory.read_byte_debug(address);
    panic!("After {max_cck} CCKs, guest byte ${address:06X} was {actual:#04x}, expected {expected:#04x}");
}

#[test]
fn held_snapshot_load_delivers_keyup_to_a_guest_during_transfer_and_with_full_queue() {
    let sources = MediaSources::default();
    for full in [false, true] {
        let mut session = keyboard_guest();
        session.machine.keyboard.key_down(0x35);
        session.machine.step_cycles(700); // Partially shifted press, no complete byte yet.
        assert_eq!(session.machine.cia_a.icr_debug() & 8, 0);
        if full {
            for _ in 0..keyboard::KEYBOARD_BUFFER_CAPACITY {
                session.machine.keyboard.enqueue_scancode(0x20);
            }
        }
        session
            .machine
            .game_ports
            .set_mouse_buttons(0, true, true, false);
        session.machine.game_ports.set_joystick(1, [true; 6]);
        let exact = session.machine.save_state();
        let mut owner = MachineOwner::from_debugger(*session, gui::ViewMode::ScreenOnly);
        let generation = owner.status().generation;
        let held = capture(&mut owner, &sources);
        assert_eq!(
            *held.state, exact,
            "capture released controls or advanced state"
        );
        assert_eq!(owner.status().generation, generation);
        execute(
            &mut owner,
            HostCommand::RestorePlayer {
                media: gui::host_commands::RestoreMedia::default(),
                json: held.file.to_json().unwrap(),
                game_id: None,
                ports: [
                    save_state::launch::DeviceKind::Mouse,
                    save_state::launch::DeviceKind::Joystick,
                ],
                resume: false,
            },
        );
        let loaded = capture(&mut owner, &sources);
        assert!(!loaded.state.game_ports.fire1_port1());
        assert!(!loaded.state.game_ports.fire1_port2());
        assert!(!loaded.state.game_ports.state.port2.is_fire2_pressed());
        assert_eq!(loaded.state.cck, held.state.cck);
        assert_eq!(loaded.state.cpu, held.state.cpu);
        let mut guest = DebuggerSession::new();
        guest.load_state(&loaded.state);
        let release_offset = if full { 11 } else { 1 };
        advance_until_received(&mut guest, 0xc01000 + release_offset, 0x94, 80_000);
        let received = |offset: u32| {
            guest
                .machine
                .physical_memory
                .read_byte_debug(0xc01000 + offset)
        };
        assert_eq!(
            received(0),
            0x95,
            "guest did not receive original key press"
        );
        if full {
            for offset in 1..=10 {
                assert_eq!(received(offset), 0xbf);
            }
        }
        assert_eq!(
            received(release_offset),
            0x94,
            "guest did not receive release"
        );
        guest.machine.keyboard.key_down(0x35);
        let next_address = 0xc01000 + release_offset + 1;
        advance_until_received(&mut guest, next_address, 0x95, 15_000);
        assert_eq!(
            guest.machine.physical_memory.read_byte_debug(next_address),
            0x95
        );
    }
}

#[test]
fn stopped_reattachment_preserves_phases_registers_media_and_rejects_old_events() {
    let mut session = keyboard_guest();
    session.machine.game_ports.apply_mouse_delta(0, 7, -4);
    session.machine.step_cycles(3);
    session
        .machine
        .game_ports
        .set_mouse_buttons(0, true, true, false);
    session.machine.game_ports.set_joystick(1, [true; 6]);
    save_state::launch::mount(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&vec![0x33; 901120]),
    )
    .unwrap();
    // The anonymous disk provides bytes without a writable host binding.
    session.machine.floppy.drive_mut(0).write_protected = true;
    let sources = session.sources.clone();
    let mut expected = session.machine.save_state();
    expected.keyboard.release_keys();
    expected.game_ports.release_controls();
    let mut owner = MachineOwner::from_debugger(*session, gui::ViewMode::ScreenOnly);
    let generation = owner.status().generation;
    execute(&mut owner, HostCommand::QuickSave);
    execute(
        &mut owner,
        HostCommand::ReconfigurePorts([DeviceKind::Mouse, DeviceKind::Joystick]),
    );
    assert_eq!(*capture(&mut owner, &sources).state, expected);
    execute(
        &mut owner,
        HostCommand::ReconfigurePorts([DeviceKind::Mouse, DeviceKind::Disconnected]),
    );
    let changed = capture(&mut owner, &sources);
    expected.game_ports.state.port2 = changed.state.game_ports.state.port2;
    assert_eq!(*changed.state, expected);
    let stale = owner.execute(HostRequest {
        id: 3,
        generation,
        view_epoch: 0,
        command: HostCommand::Run,
    });
    assert!(stale.value.unwrap_err().contains("obsolete"));
    execute(
        &mut owner,
        HostCommand::QuickLoad {
            media: gui::host_commands::RestoreMedia::default(),
            ports: [DeviceKind::Mouse, DeviceKind::Disconnected],
        },
    );
    assert_eq!(
        owner.status().ports,
        [DeviceKind::Mouse, DeviceKind::Disconnected]
    );
    assert!(owner.status().running);
    assert!(expected.paula.audio.samples_available() > 0);
    // Quick Load admits continuous playback at the saved CCK.
    expected.paula.audio.discard_samples();
    assert_eq!(*capture(&mut owner, &sources).state, expected);
    let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
    owner.publish(&video).unwrap();
    let before = capture(&mut owner, &sources);
    assert!(owner
        .execute(HostRequest {
            id: 4,
            generation: owner.status().generation,
            view_epoch: 0,
            command: HostCommand::ReconfigurePorts([DeviceKind::Joystick; 2])
        })
        .value
        .is_err());
    assert_eq!(*capture(&mut owner, &sources).state, *before.state);
}

#[test]
fn a_foreign_game_quicksave_cannot_replace_current_progress_or_association() {
    let mut session = DebuggerSession::new();
    let sources = MediaSources::default();
    let mut saved_a = SaveState::capture(&session.machine, &sources).unwrap();
    saved_a.header.association.game_id = Some("game-a".into());
    session.machine.cpu.state.set_d_long(7, 0x12345678);
    let mut saved_b = SaveState::capture(&session.machine, &sources).unwrap();
    saved_b.header.association.game_id = Some("game-b".into());
    let ports = [DeviceKind::Mouse, DeviceKind::Joystick];
    let mut owner = MachineOwner::from_debugger(session, gui::ViewMode::ScreenOnly);
    for (saved, game) in [(&saved_a, "game-a"), (&saved_b, "game-b")] {
        execute(
            &mut owner,
            HostCommand::RestorePlayer {
                media: gui::host_commands::RestoreMedia::default(),
                json: saved.to_json().unwrap(),
                game_id: Some(game.into()),
                ports,
                resume: false,
            },
        );
        if game == "game-a" {
            execute(&mut owner, HostCommand::QuickSave);
        }
    }
    assert!(owner.status().has_quicksave);
    let before = capture(&mut owner, &sources);
    let generation = owner.status().generation;
    let rejected = owner.execute(HostRequest {
        id: 3,
        generation,
        view_epoch: 0,
        command: HostCommand::QuickLoad {
            ports,
            media: gui::host_commands::RestoreMedia::default(),
        },
    });
    assert!(rejected.value.unwrap_err().contains("different game"));
    assert_eq!(owner.status().generation, generation);
    assert!(!owner.status().running);
    let after = capture(&mut owner, &sources);
    assert_eq!(after.state, before.state);
    assert_eq!(
        after.file.header.association,
        before.file.header.association
    );
    assert_eq!(
        after.file.header.association.game_id.as_deref(),
        Some("game-b")
    );
}

#[test]
fn switching_both_ways_releases_controls_and_finishes_the_full_keyboard_queue() {
    use gui::host_commands::HostObservation;
    use gui::ViewMode;
    use save_state::launch::port_kinds;

    for (before, after) in [
        (ViewMode::ScreenOnly, ViewMode::Developer),
        (ViewMode::Developer, ViewMode::ScreenOnly),
    ] {
        let mut session = keyboard_guest();
        session.machine.keyboard.key_down(0x35);
        session.machine.step_cycles(700);
        assert_eq!(session.machine.cia_a.icr_debug() & 8, 0);
        for _ in 0..keyboard::KEYBOARD_BUFFER_CAPACITY {
            session.machine.keyboard.enqueue_scancode(0x20);
        }
        session.machine.game_ports.apply_mouse_delta(0, 100, 0);
        session
            .machine
            .game_ports
            .set_mouse_buttons(0, true, true, false);
        session.machine.game_ports.set_joystick(1, [true; 6]);
        session.machine.step_cck();
        let mouse = serde_json::to_value(session.machine.game_ports.port1()).unwrap();
        assert_ne!(mouse["Mouse"]["phase_x"], 0);
        assert_ne!(mouse["Mouse"]["pending_x"], 0);

        let mut owner = MachineOwner::from_debugger(*session, before);
        let video = VideoExchange::new(vec![0; owner.video_storage_len()]);
        owner.publish(&video).unwrap();
        let initial = owner.status();
        let changed = owner.execute(initial.request(1, HostCommand::SwitchView(after)));
        assert!(changed.value.is_ok());
        assert_eq!(changed.status.view, after);
        assert_eq!(changed.status.generation, initial.generation);
        assert_eq!(changed.status.cck, initial.cck);
        assert_eq!(changed.status.view_epoch, initial.view_epoch + 1);
        let released = owner.execute(
            changed
                .status
                .request(2, HostCommand::Observe(HostObservation::MachineState)),
        );
        let Ok(HostValue::MachineState(released)) = released.value else {
            panic!("Missing stopped state");
        };
        assert!(!released.keyboard.is_key_held(0x35));
        assert!(!released.game_ports.fire1_port1());
        assert!(!released.game_ports.fire1_port2());
        assert!(!released.game_ports.state.port2.is_fire2_pressed());
        let current_mouse = serde_json::to_value(released.game_ports.port1()).unwrap();
        assert_eq!(current_mouse["Mouse"]["phase_x"], mouse["Mouse"]["phase_x"]);
        assert_eq!(current_mouse["Mouse"]["pending_x"], 0);
        assert_eq!(port_kinds(&released.game_ports), initial.ports);

        owner
            .execute(changed.status.request(3, HostCommand::Run))
            .value
            .unwrap();
        for tick in 0..29 {
            owner.advance(f64::from(tick) / 10.0, || 0.0);
            owner.publish(&video).unwrap();
        }
        let active = owner.status();
        assert!(active.gameplay_enabled());
        let report =
            owner.execute(active.request(4, HostCommand::Observe(HostObservation::MachineState)));
        let Ok(HostValue::MachineState(state)) = report.value else {
            panic!("Missing running state");
        };
        let bytes: Vec<_> = (0..12)
            .map(|offset| state.physical_memory.read_byte_debug(0xc01000 + offset))
            .collect();
        assert_eq!(bytes[0], 0x95, "the original serial transfer must finish");
        assert_eq!(
            bytes[1..11],
            [0xbf; 10],
            "the full keyboard buffer must retain its bytes"
        );
        assert_eq!(bytes[11], 0x94, "the release must follow the full buffer");
    }
}

#[test]
fn stopped_owner_snapshot_restores_exact_machine_state() {
    use gui::host_commands::RestoreMedia;
    use gui::EmulatorApp;
    use save_state::launch::DeviceKind;

    let mut session = Box::new(debugger::DebuggerSession::new());
    session.machine.step_cycles(100);
    let mut app = EmulatorApp::with_session(session);
    let json = common::snapshot_json(&mut app);
    let mut new_app = EmulatorApp::default();
    let restored = common::command(
        &mut new_app,
        HostCommand::RestorePlayer {
            json,
            media: RestoreMedia::default(),
            game_id: None,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            resume: false,
        },
    );
    assert!(restored.value.is_ok(), "{:?}", restored.value);
    assert!(!restored.status.running);
    assert_eq!(app.host.status.cck, new_app.host.status.cck);
    assert_eq!(common::snapshot(&mut app), common::snapshot(&mut new_app));
}
