//! Worker-side drive selection, mounting and saved-state observations.

#![allow(clippy::unwrap_used, clippy::panic)]

use super::MachineOwner;
use crate::commands::{HostCommand, HostRequest, HostValue, RestoreMedia, StudioCommand, ViewMode};
use crate::machine_config::{DeviceKind, MachineConfig};
use crate::media::{MachineSetup, PreparedDisk, PreparedTrack};
use crate::save_metadata::SaveAssociation;
use config::VideoStandard;
use debugger::DebuggerSession;
use machine_loop::BusResult;
use save_state::RestoreSources;

#[path = "../../../save_state/tests/support/sector_disk.rs"]
mod sector_disk;

fn execute(owner: &mut MachineOwner, command: HostCommand) -> HostValue {
    owner
        .execute(owner.status().request(1, command))
        .value
        .unwrap()
}

fn prepared_adf(standard: VideoStandard, fill: u8, name: Option<String>) -> PreparedDisk {
    let tracks = sector_disk::tracks(standard, &vec![fill; sector_disk::DISK_PAYLOAD_BYTES])
        .into_iter()
        .map(|track| PreparedTrack::Sector {
            clock_hz: standard.color_clock_hz(),
            packed_bits: track.packed_cells().unwrap().1.to_vec(),
        })
        .collect();
    PreparedDisk { tracks, name }
}

fn rom() -> Vec<u8> {
    let mut rom = vec![0; 262144];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    rom
}

fn cia_write(session: &mut DebuggerSession, address: u32, value: u8) {
    for _ in 0..12 {
        if session
            .machine
            .memory_bus
            .cpu_bus()
            .write_byte(address, value)
            == BusResult::Ready(())
        {
            session.machine.step_cck();
            return;
        }
        session.machine.step_cck();
    }
    panic!("CIA write not accepted");
}

fn finish(session: &mut DebuggerSession) -> Vec<(u64, u16)> {
    let mut result = Vec::new();
    let mut pointer = session.machine.memory_bus.agnus.dskpt;
    for _ in 0..1_000_000 {
        session.machine.step_cck();
        let next = session.machine.memory_bus.agnus.dskpt;
        if next != pointer {
            assert_eq!(next, pointer + 2);
            result.push((
                session.machine.cck,
                session
                    .machine
                    .memory_bus
                    .memory
                    .read_chip_word_debug(pointer),
            ));
            pointer = next;
        }
        if !session.machine.memory_bus.paula.dma_active {
            return result;
        }
    }
    panic!("Disk DMA timed out");
}

fn prepare_steady_read(session: &mut DebuggerSession, drive: usize) {
    let clock_hz = session.machine.config.video_standard().color_clock_hz();
    let mut drive_cck = session.machine.cck;
    let floppy = &mut session.machine.floppy;
    for _ in 0..clock_hz.div_ceil(2) {
        if floppy.drive(drive).is_ready() {
            break;
        }
        drive_cck = drive_cck.wrapping_add(1);
        floppy.step_at(drive_cck);
    }
    assert!(floppy.drive(drive).is_ready(), "DF{drive} spin-up");
    for _ in 0..clock_hz.div_ceil(5) {
        let released = floppy.pins.index_high;
        drive_cck = drive_cck.wrapping_add(1);
        floppy.step_at(drive_cck);
        if released && !floppy.pins.index_high {
            floppy.rebase_cck(session.machine.cck);
            return;
        }
    }
    panic!("DF{drive} did not reach INDEX");
}

#[test]
fn manual_disk_selection_restores_saved_sources_after_swapping_live_drives() {
    let mut owner = MachineOwner::from_debugger(DebuggerSession::new(), ViewMode::Developer);
    owner
        .machine
        .floppy
        .set_connections([true, true, false, false])
        .unwrap();
    let video = owner.machine.config.video_standard();
    let disks = [
        ("a".to_owned(), prepared_adf(video, 0x11, Some("a".into()))),
        ("b".to_owned(), prepared_adf(video, 0x22, Some("b".into()))),
    ];
    let mount = |owner: &mut MachineOwner, drive: usize, (id, disk): &(String, PreparedDisk)| {
        execute(
            owner,
            HostCommand::MountDisk {
                read_only: true,
                drive,
                prepared: Some(disk.clone()),
                disk_id: Some(id.clone()),
                name: None,
                file: None,
            },
        );
    };
    mount(&mut owner, 0, &disks[0]);
    mount(&mut owner, 1, &disks[1]);
    execute(&mut owner, HostCommand::QuickSave);
    let at_save = owner.machine.save_state();
    mount(&mut owner, 0, &disks[1]);
    mount(&mut owner, 1, &disks[0]);
    execute(
        &mut owner,
        HostCommand::QuickLoad {
            media: RestoreMedia {
                disks: Vec::from(disks),
                ..RestoreMedia::default()
            },
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        },
    );
    let current = owner.machine.save_state();
    assert_eq!(current.floppy.drives, at_save.floppy.drives);
    assert_eq!(current.cck, at_save.cck);
    assert_eq!(
        owner
            .sources
            .disks
            .each_ref()
            .map(|source| source.as_ref().and_then(|image| image.locator.as_deref())),
        [Some("a"), Some("b"), None, None]
    );
}

#[test]
fn four_owner_mounted_disks_supply_distinct_guest_dma_data_and_resume_in_flight() {
    const DMA_START: u16 = 0x2000;
    const INPUT_WORDS: u16 = 540;
    const UNTOUCHED_WORD: u16 = 0xdead;
    let final_word_address = u32::from(DMA_START) + 2 * u32::from(INPUT_WORDS - 1);

    let config = MachineConfig::default();
    let video = config.into_core().video_standard();
    let disks =
        std::array::from_fn(|drive| Some(prepared_adf(video, ((drive + 1) * 0x11) as u8, None)));
    let sources = RestoreSources {
        rom: Some(save_state::SourceImage {
            name: None,
            bytes: rom(),
        }),
        disks: disks
            .clone()
            .map(|disk| disk.map(|image| image.into_core().unwrap())),
    };
    let setup = MachineSetup {
        config,
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true; 4],
        rom: sources.rom.as_ref().unwrap().bytes.clone(),
        disks,
    };
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::commands::ViewMode::Developer,
    );
    execute(
        &mut owner,
        HostCommand::Launch {
            read_only: [true; 4],
            disk_files: Default::default(),
            rom_name: None,
            disk_names: [None, None, None, None],
            setup,
            association: SaveAssociation::default(),
        },
    );
    assert!(owner
        .status()
        .drives
        .iter()
        .all(|drive| drive.connected && drive.inserted));
    let mounted_state = owner.machine.save_state();
    // The owner exports the exact mounted state through its production codec.
    let HostValue::Snapshot(snapshot) = execute(&mut owner, HostCommand::SaveSnapshot) else {
        panic!("Missing snapshot");
    };
    let mut session = DebuggerSession::new();
    session
        .load_state_from_json_with_sources(&snapshot.json, sources.clone())
        .unwrap();
    assert_eq!(session.machine.save_state(), mounted_state);
    assert!(session
        .machine
        .floppy
        .drives()
        .iter()
        .all(|drive| drive.disk_change_flip_flop));
    cia_write(&mut session, 0xbfd100, 0xff);
    cia_write(&mut session, 0xbfd300, 0xff);
    session
        .machine
        .memory_bus
        .memory
        .write_chip_word_debug(final_word_address, UNTOUCHED_WORD);
    for drive in 0..4 {
        let select = 1 << (drive + 3);
        cia_write(&mut session, 0xbfd100, 0x7f);
        cia_write(&mut session, 0xbfd100, 0x7f & !select);
        session.machine.step_cycles(3); // CIA falling-edge capture and connector delivery.
        assert_eq!(
            session.machine.floppy.drives().map(|unit| unit.selected),
            std::array::from_fn(|unit| unit == drive),
            "DF{drive} selection for DMA read"
        );
        cia_write(&mut session, 0xbfd100, 0x7f & !select & !1);
        cia_write(&mut session, 0xbfd100, 0x7f & !select);
        session.machine.step_cycles(3);
        assert!(!session.machine.floppy.drive(drive).disk_change_flip_flop);
        prepare_steady_read(&mut session, drive);
        assert!(session
            .machine
            .memory_bus
            .write_custom_word(config::custom_reg::agnus::REGISTER_DSKPTH, 0));
        assert!(session
            .machine
            .memory_bus
            .write_custom_word(config::custom_reg::agnus::REGISTER_DSKPTL, DMA_START));
        assert!(session.machine.memory_bus.paula.set_dsksync(0x4489));
        assert!(session.machine.memory_bus.paula.set_adkcon(0x8500));
        assert!(session
            .machine
            .memory_bus
            .write_custom_word(config::custom_reg::agnus::REGISTER_DMACON, 0x8210));
        assert!(session
            .machine
            .memory_bus
            .paula
            .set_dsklen(0x8000 | INPUT_WORDS));
        session.machine.step_cycles(3);
        assert!(session
            .machine
            .memory_bus
            .paula
            .set_dsklen(0x8000 | INPUT_WORDS));
        session.machine.step_cycles(3);
        if drive == 0 {
            while session.machine.memory_bus.agnus.dskpt < 0x2040 {
                session.machine.step_cck();
            }
            // Advance into a partially received word before the file capture.
            while serde_json::to_value(&session.machine.memory_bus.paula.disk).unwrap()["word_bits"]
                == 0
            {
                session.machine.step_cck();
            }
            let saved = session.save_state_to_json().unwrap();
            let document: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_ne!(
                document["state"]["floppy"]["drives"][drive]["cell_phase"],
                0
            );
            assert!(!session.machine.floppy.drive(drive).disk_change_flip_flop);
            let mut restored = DebuggerSession::new();
            restored
                .load_state_from_json_with_sources(&saved, sources.clone())
                .unwrap();
            assert_eq!(session.machine.save_state(), restored.machine.save_state());
            session.machine.step_cck();
            restored.machine.step_cck();
            assert_eq!(
                session.machine.floppy.pins.read_data_high,
                restored.machine.floppy.pins.read_data_high
            );
            assert_eq!(finish(&mut session), finish(&mut restored));
            // Paula drops the 540th input word because the FIFO is empty when it assembles.
            // The first 539 words reach RAM, leaving the pointer at the untouched destination.
            assert_eq!(session.machine.memory_bus.agnus.dskpt, final_word_address);
            assert_eq!(
                session
                    .machine
                    .memory_bus
                    .memory
                    .read_chip_word_debug(final_word_address),
                UNTOUCHED_WORD
            );
            assert_eq!(session.machine.memory_bus.paula.dsklen & 0x3fff, 0);
            assert_ne!(session.machine.memory_bus.paula.intreqr_debug() & 0x02, 0);
            assert_eq!(session.machine.save_state(), restored.machine.save_state());
        } else {
            finish(&mut session);
        }
        let long = |address| {
            (u32::from(
                session
                    .machine
                    .memory_bus
                    .memory
                    .read_chip_word_debug(address),
            ) << 16)
                | u32::from(
                    session
                        .machine
                        .memory_bus
                        .memory
                        .read_chip_word_debug(address + 2),
                )
        };
        // WORDSYNC starts after the first sync word, so the second one is transferred.
        assert_eq!(
            session
                .machine
                .memory_bus
                .memory
                .read_chip_word_debug(u32::from(DMA_START)),
            0x4489
        );
        let decoded = ((long(0x203a) & 0x55555555) << 1) | (long(0x223a) & 0x55555555);
        assert_eq!(
            decoded,
            u32::from_be_bytes([((drive + 1) * 0x11) as u8; 4]),
            "DF{drive} data selection"
        );
        cia_write(&mut session, 0xbfd100, 0xff);
    }
}

#[test]
fn rejected_player_restore_preserves_machine_generation_and_game_association() {
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::commands::ViewMode::Developer,
    );
    execute(
        &mut owner,
        HostCommand::Launch {
            read_only: [true; 4],
            disk_files: Default::default(),
            rom_name: None,
            disk_names: [None, None, None, None],
            setup: MachineSetup {
                config: crate::machine_config::MachineConfig::default(),
                ports: [DeviceKind::Mouse, DeviceKind::Joystick],
                drives: [true, false, false, false],
                rom: rom(),
                disks: std::array::from_fn(|_| None),
            },
            association: SaveAssociation {
                game_id: Some("current".into()),
                mounted: [None, None, None, None],
            },
        },
    );
    execute(&mut owner, HostCommand::Reset);
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: crate::commands::EditRegister::D(7),
            value: 0x12345678,
        }),
    );
    let HostValue::Snapshot(before) = execute(&mut owner, HostCommand::SaveSnapshot) else {
        panic!("snapshot");
    };
    let generation = owner.status().generation;
    for (game_id, ports, expected) in [(
        Some("foreign".into()),
        [DeviceKind::Mouse, DeviceKind::Joystick],
        "different game",
    )] {
        let reply = owner.execute(HostRequest {
            id: 2,
            generation,
            view_epoch: 0,
            command: HostCommand::RestorePlayer {
                show_game: false,
                media: crate::commands::RestoreMedia::default(),
                json: before.json.clone(),
                game_id,
                ports,
                resume: true,
            },
        });
        assert!(reply.value.unwrap_err().contains(expected));
        assert_eq!(owner.status().generation, generation);
        let HostValue::Snapshot(after) = execute(&mut owner, HostCommand::SaveSnapshot) else {
            panic!("snapshot");
        };
        let before = save_state::SaveState::from_json(&before.json).unwrap();
        let mut after = save_state::SaveState::from_json(&after.json).unwrap();
        after.header.timestamp = before.header.timestamp;
        assert_eq!(after, before);
        assert!(!owner.status().running);
    }
}

#[test]
fn player_restore_accepts_changed_endpoints_and_preserves_saved_progress() {
    let mut session = DebuggerSession::new();
    session.machine.cpu.state.set_d_long(7, 0x12345678);
    session.machine.game_ports.apply_mouse_delta(0, 5, -3);
    session
        .machine
        .game_ports
        .set_mouse_buttons(0, true, true, false);
    session.machine.game_ports.set_joystick(1, [true; 6]);
    let mut saved = save_state::SaveState::capture(&session.machine, &session.sources).unwrap();
    saved.header.association.game_id = Some("current".into());
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::commands::ViewMode::Developer,
    );
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            show_game: false,
            media: crate::commands::RestoreMedia::default(),
            json: saved.to_json().unwrap(),
            game_id: Some("current".into()),
            ports: [DeviceKind::Joystick, DeviceKind::Disconnected],
            resume: false,
        },
    );
    assert_eq!(
        owner.status().ports,
        [DeviceKind::Joystick, DeviceKind::Disconnected]
    );
    let HostValue::Snapshot(snapshot) = execute(&mut owner, HostCommand::SaveSnapshot) else {
        panic!("snapshot");
    };
    let restored = save_state::SaveState::from_json(&snapshot.json).unwrap();
    assert_eq!(restored.header.association, saved.header.association);
    let mut expected = session.machine.save_state();
    let restored = restored.restore(RestoreSources::default()).unwrap();
    expected.game_ports.state.port1 = restored.game_ports.state.port1;
    expected.game_ports.state.port2 = restored.game_ports.state.port2;
    assert_eq!(*restored, expected);
}

#[test]
fn mount_eject_and_byte_reads_leave_a_selected_drive_idle() {
    let mut session = DebuggerSession::new();
    for (address, value) in [
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0x7f),
        (0xbfd100, 0x77),
    ] {
        cia_write(&mut session, address, value);
    }
    session.machine.step_cycles(2);
    assert!(session.machine.floppy.drive(0).motor_on);
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    session.machine.memory_bus.paula.dskbytr = 0x8001;
    session.machine.memory_bus.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    let video = session.machine.config.video_standard();
    save_state::machine::mount_prepared(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(prepared_adf(video, 0, None).into_core().unwrap()),
    )
    .unwrap();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    session.machine.memory_bus.paula.dskbytr = 0x8001;
    session.machine.memory_bus.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    save_state::machine::mount_prepared(&mut session.machine, &mut session.sources, 0, None)
        .unwrap();
    session.machine.memory_bus.paula.dskbytr = 0x8001;
    session.machine.memory_bus.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    assert!(session.machine.floppy.drive(0).selected);
    assert!(session.machine.floppy.drive(0).motor_on);
}

#[test]
fn mounting_a_sector_disk_prepared_for_the_other_clock_warns_once() {
    use crate::commands::{FloppyLogEntry, FrontendEvent};
    use machine_loop::floppy::TRACKS_PER_DISK;

    let config = config::A500Config::standard_1mb(VideoStandard::Pal);
    let mut owner =
        MachineOwner::from_debugger(DebuggerSession::from_config(config), ViewMode::Developer);
    let clock_hz = VideoStandard::Ntsc.color_clock_hz();
    let mut tracks = vec![PreparedTrack::Empty; TRACKS_PER_DISK];
    let mut packed_bits = vec![0; (clock_hz / 5 / 7).div_ceil(8) as usize];
    packed_bits[0] = 0x80;
    tracks[0] = PreparedTrack::Sector {
        clock_hz,
        packed_bits,
    };
    execute(
        &mut owner,
        HostCommand::MountDisk {
            read_only: true,
            drive: 0,
            prepared: Some(PreparedDisk { tracks, name: None }),
            disk_id: None,
            name: None,
            file: None,
        },
    );
    // Initial media preparation can queue a warning before the desktop writer starts.
    let (writer, log) = async_channel::unbounded();
    owner.attach_floppy_log(writer);
    let events = owner.take_disk_lifecycle();
    let [FrontendEvent::MediaClockWarning { drive, message }] = events.as_slice() else {
        panic!("Expected one drive-clock warning, got {events:?}");
    };
    assert_eq!(*drive, 0);
    assert!(message.contains("prepared for NTSC"));
    assert!(message.contains("machine uses PAL"));
    assert!(message.contains("Disk access may behave differently"));
    let FloppyLogEntry::ClockWarning {
        drive: logged_drive,
        message: logged_message,
    } = log.try_recv().unwrap()
    else {
        panic!("Expected a warning in the desktop log queue");
    };
    assert_eq!((logged_drive, &logged_message), (*drive, message));
    assert!(owner.take_disk_lifecycle().is_empty());
    assert!(log.try_recv().is_err());
}
