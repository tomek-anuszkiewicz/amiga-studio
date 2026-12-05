#![allow(clippy::unwrap_used, clippy::panic)]
#[cfg(not(target_arch = "wasm32"))]
mod common;

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop-app-tests"))]
#[path = "player_drives/delayed_write.rs"]
mod delayed_write;

#[cfg(not(target_arch = "wasm32"))]
#[path = "player_drives/extended_copy.rs"]
mod extended_copy;

use debugger::DebuggerSession;
use gui::host_commands::{
    DiskFile, GameStartup, HostCommand, HostReply, HostRequest, HostValue, RestoreMedia,
    StudioCommand, StudioValue,
};
use gui::host_owner::{select_manual_disks, DiskChoice, MachineOwner};
use gui::host_video::VideoExchange;
use gui::EditRegister;
use physical_memory::{AddressBus, BusResult};
use save_state::disk_image::tracks_match_adf;
use save_state::launch::{DeviceKind, MachineSetup, StartupDisk};
use save_state::{SaveAssociation, SavedDrive, SourceImage};
use std::{fs, path::Path};

fn rom() -> Vec<u8> {
    let mut rom = vec![0; 262144];
    rom[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    rom[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    rom
}
fn execute(owner: &mut MachineOwner, command: HostCommand) -> HostValue {
    request(owner, command).value.unwrap()
}

fn request(owner: &mut MachineOwner, command: HostCommand) -> HostReply {
    owner.execute(owner.status().request(1, command))
}
fn cia_write(session: &mut DebuggerSession, address: u32, value: u8) {
    for _ in 0..12 {
        if session.machine.memory_bus().write_byte(address, value) == BusResult::Ready(()) {
            session.machine.step_cck();
            return;
        }
        session.machine.step_cck();
    }
    panic!("CIA write not accepted");
}
fn finish(session: &mut DebuggerSession) -> Vec<(u64, u16)> {
    let mut result = Vec::new();
    let mut pointer = session.machine.agnus.dskpt;
    for _ in 0..1_000_000 {
        session.machine.step_cck();
        let next = session.machine.agnus.dskpt;
        if next != pointer {
            assert_eq!(next, pointer + 2);
            result.push((
                session.machine.cck,
                session
                    .machine
                    .physical_memory
                    .read_chip_word_debug(pointer),
            ));
            pointer = next;
        }
        if !session.machine.paula.dma_active {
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

const ADF_BYTES: usize = 901_120;
// The sector needs up to 541 raw words after sync. Request one spare because
// Paula can omit the final DMA word when its read FIFO is empty.
const ADF_SECTOR_READ_WORDS: u16 = 541 + 1;
const WRITTEN_SYNC: u16 = 0x9124;
const WRITE_WORDS: [u16; 8] = [
    0xaaaa,
    WRITTEN_SYNC,
    0x9254,
    0xaa49,
    0x24a9,
    0x2a52,
    0x492a,
    0x9292,
];

fn owner_with_latched_motors() -> MachineOwner {
    MachineOwner::from_debugger(
        *session_with_latched_motors([true, true, true, false]),
        gui::ViewMode::Developer,
    )
}

fn session_with_latched_motors(connections: [bool; 4]) -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::new());
    save_state::launch::install_rom(
        &mut session.machine,
        &mut session.sources,
        save_state::SourceImage {
            name: None,
            bytes: rom(),
        },
    )
    .unwrap();
    session
        .sources
        .name_images(Some("pal.rom".into()), Default::default());
    session.machine.physical_memory.map_chip_ram_to_low_memory();

    session.machine.floppy.set_connections(connections).unwrap();
    let selected = connections
        .into_iter()
        .enumerate()
        .fold(0x7f, |levels, (drive, connected)| {
            levels & !(u8::from(connected) << (drive + 3))
        });
    for (address, value) in [
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0x7f),
        (0xbfd100, selected),
    ] {
        cia_write(&mut session, address, value);
    }
    session.machine.step_cycles(3);
    assert_eq!(
        session
            .machine
            .floppy
            .drives()
            .each_ref()
            .map(|drive| drive.motor_on),
        connections
    );
    session
}

fn mount(owner: &mut MachineOwner, drive: usize, id: Option<&str>, source: Option<u8>) {
    execute(
        owner,
        HostCommand::MountDisk {
            file: None,
            name: None,
            drive,
            disk_id: id.map(str::to_owned),
            bytes: source.map(|fill| vec![fill; ADF_BYTES]),
        },
    );
}

fn guest_dma(
    owner: &mut MachineOwner,
    drive: usize,
    address: u16,
    length: u16,
    sync: u16,
    fields: usize,
) {
    use config::custom_reg::{agnus, paula};

    // Select the mounted disk, then poll the active-low READY bit on CIA-A.
    let select = 0x7f & !(1 << (drive + 3));
    let wait_for_ready = vec![
        0x13, 0xfc, 0, select, 0, 0xbf, 0xd1, 0, // MOVE.B #select,$BFD100
        0x08, 0x39, 0, 5, 0, 0xbf, 0xe0, 1, // BTST #5,$BFE001
        0x66, 0xf6, // BNE.S back to BTST
        0x60, 0xfe, // BRA.S here once ready
    ];
    let ready_pc = 0x10000 + wait_for_ready.len() as u32 - 2;
    load_guest_program(owner, wait_for_ready);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    let mut tick = 0;
    for field in 0..=26 {
        let HostValue::Studio(StudioValue::Cpu(cpu)) =
            execute(owner, HostCommand::Studio(StudioCommand::ReadCpu))
        else {
            panic!("Missing guest CPU state");
        };
        if cpu.instruction_pc() == ready_pc {
            break;
        }
        assert!(field < 26, "DF{drive} did not report READY");
        run_field(owner, &exchange, &mut tick);
    }

    let mut program = Vec::new();
    for (register, value) in [
        (paula::REGISTER_DSKLEN, 0),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, address),
        (paula::REGISTER_DSKSYNC, sync),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_DSKLEN, length),
        (paula::REGISTER_DSKLEN, length),
    ] {
        // MOVE.W #value,$DFFxxx; the guest starts Paula DMA through the bus.
        program.extend([0x33, 0xfc]);
        program.extend(value.to_be_bytes());
        program.extend((0xdff000 + u32::from(register)).to_be_bytes());
    }
    program.extend([0x60, 0xfe]);
    load_guest_program(owner, program);
    for _ in 0..fields {
        run_field(owner, &exchange, &mut tick);
    }
}

fn load_guest_program(owner: &mut MachineOwner, program: Vec<u8>) {
    execute(
        owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x10000,
            bytes: program,
            restart_instruction: false,
        }),
    );
    execute(
        owner,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::PC,
            value: 0x10000,
        }),
    );
}

fn run_field(owner: &mut MachineOwner, exchange: &VideoExchange, tick: &mut u32) {
    execute(owner, HostCommand::Studio(StudioCommand::StepField));
    run_until_paused(owner, exchange, tick);
}

fn run_until_paused(owner: &mut MachineOwner, exchange: &VideoExchange, tick: &mut u32) {
    loop {
        owner.publish(exchange).unwrap();
        exchange
            .try_consume(owner.status().generation, |_, _| ())
            .unwrap();
        if !owner.status().running {
            return;
        }
        *tick += 1;
        assert!(*tick < 1000, "Guest did not reach the field boundary");
        owner.advance(f64::from(*tick) / 1000.0, || 0.0);
    }
}

fn guest_write(owner: &mut MachineOwner, drive: usize, words: [u16; 8]) {
    execute(
        owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x2000,
            bytes: words.into_iter().flat_map(u16::to_be_bytes).collect(),
            restart_instruction: false,
        }),
    );
    guest_dma(owner, drive, 0x2000, 0xc008, WRITTEN_SYNC, 1);
}

fn guest_read(owner: &mut MachineOwner, drive: usize, sync: u16, word_count: u16) -> Vec<u16> {
    let length = usize::from(word_count) * 2;
    let mut destination = vec![0; length];
    destination.extend(0xdeadu16.to_be_bytes());
    execute(
        owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x4000,
            bytes: destination,
            restart_instruction: false,
        }),
    );
    let fields = 11.max(usize::from(word_count).div_ceil(600) + 2);
    guest_dma(owner, drive, 0x4000, 0x8000 | word_count, sync, fields);
    let mut bytes = Vec::new();
    for offset in (0..length + 2).step_by(gui::host_commands::MAX_INSPECTION_BYTES) {
        let HostValue::Studio(StudioValue::Memory { bytes: block, .. }) = execute(
            owner,
            HostCommand::Studio(StudioCommand::ReadMemory {
                address: 0x4000 + offset as u32,
                length: (length + 2 - offset).min(gui::host_commands::MAX_INSPECTION_BYTES),
            }),
        ) else {
            panic!("Missing guest DMA buffer");
        };
        bytes.extend(block);
    }
    assert_eq!(bytes[length..], [0xde, 0xad]);
    bytes[..length]
        .chunks_exact(2)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .collect()
}

fn guest_read_marker(owner: &mut MachineOwner, drive: usize) -> Vec<u16> {
    guest_read(owner, drive, WRITTEN_SYNC, 6)
}

fn guest_reads_raw_marker(owner: &mut MachineOwner, drive: usize) -> bool {
    // The recording can start between the word boundaries of a formatted sector.
    // Read more than one revolution and search for the entire bit sequence.
    contains_raw_marker(&guest_read(owner, drive, 0x4489, 6800))
}

fn contains_raw_marker(words: &[u16]) -> bool {
    let bits = |word: u16| (0..u16::BITS).rev().map(move |bit| word & (1 << bit) != 0);
    let track: Vec<_> = words.iter().copied().flat_map(bits).collect();
    let marker: Vec<_> = WRITE_WORDS[1..].iter().copied().flat_map(bits).collect();
    track.windows(marker.len()).any(|window| window == marker)
}

fn guest_read_adf_payload(owner: &mut MachineOwner, drive: usize) -> [u32; 128] {
    let words = guest_read(owner, drive, 0x4489, ADF_SECTOR_READ_WORDS);
    // A transfer may start after the first or second sync word of a sector.
    let odd = if words[0] == 0x4489 { 29 } else { 28 };
    decode_guest_payload(&words, odd)
}

fn guest_read_sector_zero(owner: &mut MachineOwner, drive: usize) -> [u32; 128] {
    let words = guest_read(owner, drive, 0x4489, 6800);
    decode_track_zero_sector(&words, 0)
}

fn decode_track_zero_sector(words: &[u16], sector: u8) -> [u32; 128] {
    let expected_header = u32::from_be_bytes([0xff, 0, sector, 11 - sector]);
    let window = words
        .windows(541)
        .find(|window| {
            let odd_header = (u32::from(window[1]) << 16) | u32::from(window[2]);
            let even_header = (u32::from(window[3]) << 16) | u32::from(window[4]);
            window[0] == 0x4489
                && (((odd_header & 0x5555_5555) << 1) | (even_header & 0x5555_5555))
                    == expected_header
        })
        .unwrap_or_else(|| panic!("Guest DMA did not read track zero, sector {sector}"));
    decode_guest_payload(window, 29)
}

fn decode_guest_payload(words: &[u16], odd: usize) -> [u32; 128] {
    let even = odd + 256;
    let long = |index| (u32::from(words[index]) << 16) | u32::from(words[index + 1]);
    std::array::from_fn(|index| {
        ((long(odd + index * 2) & 0x55555555) << 1) | (long(even + index * 2) & 0x55555555)
    })
}

struct Captured {
    document: save_state::SaveState,
    state: Box<machine_loop::A500State>,
    header: save_state::SaveStateHeader,
}

fn captured_state(owner: &mut MachineOwner) -> Box<machine_loop::A500State> {
    let HostValue::MachineState(state) = execute(
        owner,
        HostCommand::Observe(gui::host_commands::HostObservation::MachineState),
    ) else {
        panic!("Missing full machine state");
    };
    state
}

fn snapshot_json(owner: &mut MachineOwner) -> String {
    let HostValue::Snapshot(json) = execute(owner, HostCommand::SaveSnapshot) else {
        panic!("Missing machine snapshot");
    };
    json
}

fn saved_machine(owner: &mut MachineOwner) -> Captured {
    let document = save_state::SaveState::from_json(&snapshot_json(owner)).unwrap();
    Captured {
        header: document.header.clone(),
        state: captured_state(owner),
        document,
    }
}

fn raw_tracks(state: &machine_loop::A500State, drive: usize) -> serde_json::Value {
    serde_json::to_value(&state.floppy.drives[drive]).unwrap()["track_data"].clone()
}

fn file_mount(drive: usize, id: &str, path: &Path) -> HostCommand {
    HostCommand::MountDisk {
        drive,
        disk_id: Some(id.into()),
        file: Some(DiskFile::Native(path.to_owned())),
        bytes: None,
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
    }
}

fn quick_load(owner: &MachineOwner, disks: &[(&str, &Path)]) -> HostCommand {
    HostCommand::QuickLoad {
        ports: owner.status().ports,
        media: RestoreMedia {
            disk_files: disks
                .iter()
                .map(|(id, path)| ((*id).into(), DiskFile::Native((*path).to_owned())))
                .collect(),
            ..RestoreMedia::default()
        },
    }
}

fn read_only(drive: usize, read_only: bool) -> HostCommand {
    HostCommand::SetDiskReadOnly { drive, read_only }
}

fn guest_disk_status(owner: &mut MachineOwner, control_levels: &[u8]) -> u8 {
    let mut program = Vec::new();
    for &level in control_levels {
        program.extend([0x13, 0xfc, 0, level, 0, 0xbf, 0xd1, 0]); // MOVE.B #level,CIA-B PRB
    }
    program.extend([0x10, 0x39, 0, 0xbf, 0xe0, 1, 0x60, 0xf8]); // Read CIA-A PRA into D0 in a loop.
    load_guest_program(owner, program);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    run_field(owner, &exchange, &mut 0);
    let HostValue::Studio(StudioValue::Cpu(cpu)) =
        execute(owner, HostCommand::Studio(StudioCommand::ReadCpu))
    else {
        panic!("Missing guest CPU state");
    };
    cpu.d_byte(0) & 0x0c // Active-low write protection (PA3) and change (PA2).
}

fn game_reset(disks: [Option<(&str, &Path)>; 4]) -> HostCommand {
    HostCommand::ResetPlayer(Some(GameStartup {
        game_id: "game".into(),
        disk_files: disks.map(|disk| disk.map(|(_, path)| DiskFile::Native(path.to_owned()))),
        disks: disks.map(|disk| {
            disk.map(|(id, _)| StartupDisk {
                name: None,
                id: id.into(),
                bytes: None,
            })
        }),
    }))
}

fn pause(owner: &mut MachineOwner) {
    execute(owner, HostCommand::Pause);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    run_until_paused(owner, &exchange, &mut 0);
}

/// AmigaDOS sector zero of track zero, including an optional label.
fn sector_zero(data: &[u8; 512], label: u32) -> Vec<u8> {
    const MASK: u32 = 0x5555_5555;
    fn pair(word: u32) -> [u32; 2] {
        [(word >> 1) & MASK, word & MASK]
    }
    let mut header = Vec::new();
    for word in [0xff00_000b, label, 0, 0, 0] {
        header.extend(pair(word));
    }
    let data_words = data
        .chunks_exact(4)
        .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()));
    let odd = data_words.clone().map(|word| pair(word)[0]);
    let even = data_words.map(|word| pair(word)[1]);
    let payload: Vec<_> = odd.chain(even).collect();
    let checksum = |words: &[u32]| {
        words
            .iter()
            .copied()
            .reduce(|left, right| left ^ right)
            .unwrap()
    };
    let header_check = pair(checksum(&header));
    let payload_check = pair(checksum(&payload));
    let mut bytes = vec![0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89, 0x44, 0x89];
    let mut previous = 0x89u8;
    for data in header
        .into_iter()
        .chain(header_check)
        .chain(payload_check)
        .chain(payload)
        .flat_map(u32::to_be_bytes)
    {
        let encoded = data | (!(data << 1 | data >> 1 | previous << 7) & 0xaa);
        bytes.push(encoded);
        previous = encoded;
    }
    bytes
}

fn indexed_sector_write(data: &[u8; 512]) -> (Vec<u8>, Vec<u8>) {
    use config::custom_reg::{agnus, paula};
    let sector = sector_zero(data, 0x1234_5678);
    let length = 0xc000 | sector.len() as u16 / 2;
    let mut program = vec![
        0x13, 0xfc, 0, 0x77, 0x00, 0xbf, 0xd1, 0x00, // Select DF0, lower head.
        0x08, 0x39, 0x00, 0x05, 0x00, 0xbf, 0xe0, 0x01, // Test active-low READY.
        0x66, 0xf6, // Wait for spin-up.
        0x10, 0x39, 0x00, 0xbf, 0xdd, 0x00, // Clear an earlier CIA-B INDEX interrupt.
        0x08, 0x39, 0x00, 0x04, 0x00, 0xbf, 0xdd, 0x00, // Test pending INDEX.
        0x67, 0xf6, // Wait for a new index pulse.
    ];
    for (register, value) in [
        (paula::REGISTER_DSKLEN, 0),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, 0x2000),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_DSKLEN, length),
        (paula::REGISTER_DSKLEN, length),
    ] {
        program.extend([0x33, 0xfc]);
        program.extend(value.to_be_bytes());
        program.extend((0xdff000 + u32::from(register)).to_be_bytes());
    }
    program.extend([0x60, 0xfe]);
    (sector, program)
}

fn write_at_index(owner: &mut MachineOwner, data: &[u8; 512]) {
    let (sector, program) = indexed_sector_write(data);
    execute(
        owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: 0x2000,
            bytes: sector,
            restart_instruction: false,
        }),
    );
    let done = 0x10000 + program.len() as u32 - 2;
    load_guest_program(owner, program);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    let mut tick = 0;
    for fields in 0..=38 {
        run_field(owner, &exchange, &mut tick);
        let HostValue::Studio(StudioValue::Cpu(cpu)) =
            execute(owner, HostCommand::Studio(StudioCommand::ReadCpu))
        else {
            panic!("Missing guest CPU state");
        };
        if cpu.instruction_pc() == done {
            break;
        }
        assert!(fields < 38, "The guest did not reach disk DMA setup");
    }
    run_field(owner, &exchange, &mut tick);
    run_field(owner, &exchange, &mut tick);
    let state = captured_state(owner);
    assert_eq!(
        state.agnus.dskpt, 0x2440,
        "the guest reached the disk write"
    );
    assert!(
        state.floppy.pins.write_enable_high,
        "the drive finished consuming the write"
    );
}

#[test]
fn player_reset_keeps_unchanged_writable_media_and_reopens_changed_startup_assignments() {
    let directory = tempfile::tempdir().unwrap();
    let paths = ["a.adf", "b.adf", "c.adf"].map(|name| directory.path().join(name));
    for (path, fill) in paths.iter().zip([0, 0x11, 0x22]) {
        fs::write(path, vec![fill; ADF_BYTES]).unwrap();
    }
    let mut owner = owner_with_latched_motors();
    let mut initial = saved_machine(&mut owner);
    initial.document.header.association.game_id = Some("game".into());
    let ports = owner.status().ports;
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            start: false,
            json: initial.document.to_json().unwrap(),
            media: RestoreMedia::default(),
            game_id: Some("game".into()),
            ports,
            resume: false,
        },
    );
    for (drive, id) in [(0, "a"), (1, "b"), (2, "c")] {
        execute(&mut owner, file_mount(drive, id, &paths[drive]));
        execute(&mut owner, read_only(drive, false));
    }
    guest_write(&mut owner, 0, WRITE_WORDS);
    assert_eq!(guest_read_marker(&mut owner, 0), WRITE_WORDS[2..]);
    let written = captured_state(&mut owner);
    execute(&mut owner, HostCommand::QuickSave);
    assert_eq!(fs::read(&paths[0]).unwrap(), vec![0; ADF_BYTES]);

    let missing = directory.path().join("missing.adf");
    let invalid = directory.path().join("invalid.adf");
    fs::write(&invalid, b"short image").unwrap();
    for (index, bad, message) in [
        (2, &missing, "unavailable"),
        (2, &invalid, "Unsupported ADF length"),
        (3, &paths[2], "disconnected"),
    ] {
        let prior = owner.status();
        let mut startup = [Some(("b", paths[1].as_path())), None, None, None];
        startup[index] = Some(("bad", bad));
        let reply = request(&mut owner, game_reset(startup));
        let error = reply.value.unwrap_err();
        assert!(
            error.contains(message) && error.contains(&format!("DF{index}")),
            "{error}"
        );
        assert_eq!(reply.status.drives, prior.drives);
        assert_eq!(reply.status.generation, prior.generation);
        assert_eq!(captured_state(&mut owner), written);
    }

    let reset = request(
        &mut owner,
        game_reset([Some(("a", &paths[0])), None, Some(("b", &paths[1])), None]),
    );
    assert!(reset.status.running);
    assert_eq!(reset.status.cck, 0);
    assert_eq!(
        reset.status.drives.map(|drive| drive.read_only),
        [false, true, true, true]
    );
    let HostValue::PlayerReset(ids) = reset.value.unwrap() else {
        panic!("Missing reset disk association");
    };
    assert_eq!(ids, [Some("a".into()), None, Some("b".into()), None]);
    let reset = captured_state(&mut owner);
    assert_eq!(raw_tracks(&reset, 0), raw_tracks(&written, 0));
    assert!(!reset.floppy.drives[1].disk_inserted);
    assert_eq!(
        tracks_match_adf(&reset.floppy.drives[2], &fs::read(&paths[1]).unwrap()),
        Some(true)
    );
    assert!(!reset.floppy.drives[3].connected);

    let command = quick_load(
        &owner,
        &[("a", &paths[0]), ("b", &paths[1]), ("c", &paths[2])],
    );
    let HostValue::PlayerRestored(association) = execute(&mut owner, command) else {
        panic!("Missing restored disk association");
    };
    assert_eq!(
        association.mounted,
        [Some("a".into()), Some("b".into()), Some("c".into()), None]
    );
    let loaded = captured_state(&mut owner);
    assert_eq!(loaded.cck, written.cck);
    assert_eq!(loaded.cpu, written.cpu);
    assert_eq!(loaded.physical_memory, written.physical_memory);
    assert_eq!(
        tracks_match_adf(&loaded.floppy.drives[0], &fs::read(&paths[0]).unwrap()),
        Some(true)
    );
    assert_eq!(
        owner.status().drives.map(|drive| drive.inserted),
        [true, true, true, false]
    );
    assert_eq!(
        owner.status().drives.map(|drive| drive.read_only),
        [false, false, false, true]
    );
    pause(&mut owner);
    assert!(!guest_reads_raw_marker(&mut owner, 0));
    assert_eq!(guest_read_adf_payload(&mut owner, 1), [0x1111_1111; 128]);
    assert_eq!(guest_read_adf_payload(&mut owner, 2), [0x2222_2222; 128]);
}

#[test]
fn writable_mount_excludes_other_disk_ids_for_the_same_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shared.adf");
    let other_path = directory.path().join("other.adf");
    fs::write(&path, vec![0; ADF_BYTES]).unwrap();
    fs::write(&other_path, vec![0; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "first", &path));
    execute(&mut owner, file_mount(1, "second", &path));
    execute(&mut owner, file_mount(2, "same-bytes", &other_path));
    // Pulse STEP on all three mounted drives, then select only DF0.
    assert_eq!(guest_disk_status(&mut owner, &[0x46, 0x47, 0x77]), 0x04);
    let original = owner.status().drives;
    let rejected = request(&mut owner, read_only(0, false));
    assert!(rejected.value.unwrap_err().contains("DF1"));
    assert_eq!(rejected.status.drives, original);
    assert_eq!(guest_disk_status(&mut owner, &[]), 0x04);

    mount(&mut owner, 1, None, None);
    let mut expected = captured_state(&mut owner).floppy.drives;
    expected[0].write_protected = false;
    expected[0].disk_change_flip_flop = true;
    execute(&mut owner, read_only(0, false));
    assert!(
        captured_state(&mut owner).floppy.drives == expected,
        "Unlocking DF0 must change only its write protection and disk-change signal"
    );
    assert_eq!(guest_disk_status(&mut owner, &[]), 0x08);
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]), 0x0c);
    execute(&mut owner, read_only(0, false));
    assert_eq!(guest_disk_status(&mut owner, &[]), 0x0c);
    execute(&mut owner, read_only(2, false));
    let rejected = request(&mut owner, file_mount(1, "second", &path));
    assert!(rejected.value.unwrap_err().contains("DF0"));
    assert!(!rejected.status.drives[1].inserted);
    assert!(!rejected.status.drives[0].read_only && !rejected.status.drives[2].read_only);
    mount(&mut owner, 0, None, None);
    execute(&mut owner, file_mount(1, "second", &path));
    assert!(owner.status().drives[1].read_only);
    execute(&mut owner, read_only(1, false));
    assert!(!owner.status().drives[1].read_only);
}

#[test]
fn failed_adf_update_preserves_the_file_and_blocks_replacement_until_retry_or_discard() {
    for retry in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("source.adf");
        let other = directory.path().join("replacement.adf");
        let original = vec![0x11; ADF_BYTES];
        let replacement = vec![0x22; ADF_BYTES];
        fs::write(&path, &original).unwrap();
        fs::write(&other, &replacement).unwrap();
        let mut owner = owner_with_latched_motors();
        execute(&mut owner, file_mount(0, "source", &path));
        execute(&mut owner, read_only(0, false));
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut blocked = writable.clone();
        blocked.set_readonly(true);
        fs::set_permissions(&path, blocked).unwrap();
        let data = [0x93; 512];
        write_at_index(&mut owner, &data);
        let failed = owner.status().drives[0];
        assert!(failed.write_failed && failed.inserted && !failed.read_only);
        assert_eq!(fs::read(&path).unwrap(), original);
        for command in [
            file_mount(0, "replacement", &other),
            HostCommand::MountDisk {
                drive: 0,
                disk_id: None,
                file: None,
                bytes: None,
                name: None,
            },
        ] {
            let reply = request(&mut owner, command);
            let error = reply.value.unwrap_err();
            assert!(
                error.contains("DF0") && error.contains("source.adf"),
                "{error}"
            );
            assert_eq!(reply.status.drives[0], failed);
        }

        // Capture after DMA finishes but while the host still owns the failed update.
        execute(&mut owner, HostCommand::QuickSave);
        let captured = saved_machine(&mut owner);
        assert_eq!(captured.header.read_only, [false, true, true, true]);
        let generation = owner.status().generation;
        let captured_drive = owner.status().drives[0];
        for view in [gui::ViewMode::ScreenOnly, gui::ViewMode::Developer] {
            execute(&mut owner, HostCommand::SwitchView(view));
            let current = owner.status();
            assert_eq!(current.view, view);
            assert_eq!(current.generation, generation);
            assert_eq!(current.cck, captured.state.cck);
            assert_eq!(current.drives[0], captured_drive);
            assert!(current.has_quicksave);
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        assert_eq!(
            saved_machine(&mut owner).header.association,
            captured.header.association
        );
        execute(
            &mut owner,
            HostCommand::Studio(StudioCommand::SetRegister {
                register: EditRegister::D(7),
                value: 0xb16b_00b5,
            }),
        );
        let before_load = captured_state(&mut owner);
        let load = quick_load(&owner, &[("source", &path)]);
        let reply = request(&mut owner, load);
        assert!(reply.value.unwrap_err().contains("Retry or discard"));
        assert_eq!(reply.status.generation, generation);
        assert_eq!(reply.status.drives[0], failed);
        assert_eq!(captured_state(&mut owner), before_load);
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::set_permissions(&path, writable).unwrap();
        let mut expected = original;
        if retry {
            execute(&mut owner, HostCommand::RetryDiskWrite { drive: 0 });
            expected[..512].copy_from_slice(&data);
            let load = quick_load(&owner, &[("source", &path)]);
            execute(&mut owner, load);
            assert_eq!(owner.status().generation, generation + 1);
            assert_eq!(captured_state(&mut owner).cpu, captured.state.cpu);
            pause(&mut owner);
            assert!(!owner.status().drives[0].write_failed);
        } else {
            execute(&mut owner, HostCommand::DiscardDiskWrite { drive: 0 });
        }
        assert_eq!(fs::read(&path).unwrap(), expected);
        execute(&mut owner, file_mount(0, "replacement", &other));
        assert_eq!(fs::read(&other).unwrap(), replacement);
        assert!(owner.status().drives[0].read_only);
    }
}

#[test]
fn manual_disk_selection_restores_saved_sources_after_swapping_live_drives() {
    let a = SourceImage {
        name: None,
        bytes: vec![0x11],
    };
    let b = SourceImage {
        name: None,
        bytes: vec![0x22],
    };
    let mut live = SaveAssociation {
        game_id: None,
        mounted: [Some("a".into()), Some("b".into()), None, None],
    };
    let saved = live.clone();
    let saved_drives = saved.mounted.each_ref().map(|id| SavedDrive {
        inserted: id.is_some(),
        locator: None,
    });
    live.mounted.swap(0, 1);
    let offered = [
        DiskChoice::mounted_image(0, live.mounted[0].as_deref(), &b),
        DiskChoice::mounted_image(1, live.mounted[1].as_deref(), &a),
    ];
    let restored = select_manual_disks(
        saved_drives,
        &saved,
        &live,
        &RestoreMedia::default(),
        true,
        &offered,
    )
    .unwrap();
    assert_eq!(
        restored.map(|disk| disk.and_then(|disk| disk.source_image())),
        [Some(&a), Some(&b), None, None]
    );
}

#[test]
fn manual_quick_load_rejects_an_unavailable_later_drive_and_retries_the_same_slot() {
    let directory = tempfile::tempdir().unwrap();
    let early = directory.path().join("early.adf");
    let late = directory.path().join("late.adf");
    let live = directory.path().join("live.adf");
    let copies = directory.path().join("copies");
    fs::create_dir(&copies).unwrap();
    let old_copy = copies.join(late.file_name().unwrap());
    let original_late = vec![0x22; ADF_BYTES];
    let original_early = vec![0x11; ADF_BYTES];
    let original_live = vec![0x55; ADF_BYTES];
    for (path, bytes) in [
        (&early, &original_early),
        (&late, &original_late),
        (&old_copy, &original_late),
        (&live, &original_live),
    ] {
        fs::write(path, bytes).unwrap();
    }
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "early", &early));
    execute(&mut owner, file_mount(2, "late", &late));
    execute(&mut owner, read_only(0, false));
    let saved = captured_state(&mut owner);
    execute(&mut owner, HostCommand::QuickSave);

    execute(&mut owner, file_mount(0, "live", &live));
    execute(&mut owner, read_only(0, false));
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::D(7),
            value: 0x9876_5432,
        }),
    );
    mount(&mut owner, 2, None, None);
    let ports = owner.status().ports;
    let load = || HostCommand::QuickLoad {
        ports,
        media: RestoreMedia {
            disks: vec![(
                "late".into(),
                save_state::SourceImage {
                    name: late.to_str().map(str::to_owned),
                    bytes: original_late.clone(),
                },
            )],
            disk_files: vec![
                ("early".into(), DiskFile::Native(early.clone())),
                ("late".into(), DiskFile::Native(late.clone())),
                ("copy".into(), DiskFile::Native(old_copy.clone())),
                ("live".into(), DiskFile::Native(live.clone())),
            ],
            ..RestoreMedia::default()
        },
    };

    fs::remove_file(&late).unwrap();
    for running in [false, true] {
        if running {
            fs::write(&late, b"short image").unwrap();
            execute(&mut owner, HostCommand::Run);
        }
        let before = saved_machine(&mut owner);
        let status = owner.status();
        assert_eq!(status.running, running);
        let reply = request(&mut owner, load());
        let error = reply.value.unwrap_err();
        assert!(
            error.contains("DF2") && error.contains("late.adf"),
            "{error}"
        );
        assert_eq!(reply.status.generation, status.generation);
        assert_eq!(reply.status.running, running);
        assert_eq!(reply.status.drives, status.drives);
        assert!(reply.status.has_quicksave);
        let after = saved_machine(&mut owner);
        assert_eq!(after.state, before.state);
        assert_eq!(after.header.association, before.header.association);
        assert_eq!(after.header.read_only, before.header.read_only);
        assert_eq!(after.document.saved_drives()[0].locator, live.to_str());
        assert_eq!(fs::read(&early).unwrap(), original_early);
        assert_eq!(fs::read(&old_copy).unwrap(), original_late);
        assert_eq!(fs::read(&live).unwrap(), original_live);
        if running {
            assert_eq!(fs::read(&late).unwrap(), b"short image");
        } else {
            assert!(!late.exists());
        }
    }

    pause(&mut owner);
    write_at_index(&mut owner, &[0x73; 512]);
    let mut current_live = original_live;
    current_live[..512].fill(0x73);
    assert_eq!(fs::read(&live).unwrap(), current_live);
    assert_eq!(fs::read(&early).unwrap(), original_early);

    let current_late = vec![0x68; ADF_BYTES];
    fs::write(&late, &current_late).unwrap();
    let generation = owner.status().generation;
    let HostValue::PlayerRestored(association) = execute(&mut owner, load()) else {
        panic!("Missing restored disk association");
    };
    assert_eq!(
        association.mounted,
        [Some("early".into()), None, Some("late".into()), None]
    );
    assert_eq!(owner.status().generation, generation + 1);
    assert!(owner.status().running);
    let restored = captured_state(&mut owner);
    assert_eq!(restored.cpu, saved.cpu);
    assert_eq!(restored.cck, saved.cck);
    assert_eq!(restored.physical_memory, saved.physical_memory);
    pause(&mut owner);
    assert_eq!(guest_read_sector_zero(&mut owner, 2), [0x6868_6868; 128]);
    assert_eq!(fs::read(&old_copy).unwrap(), original_late);
    assert_eq!(fs::read(&late).unwrap(), current_late);
    assert_eq!(fs::read(&live).unwrap(), current_live);
}

#[test]
fn four_owner_mounted_disks_supply_distinct_guest_dma_data_and_resume_in_flight() {
    let sources = save_state::MediaSources {
        rom: Some(save_state::SourceImage {
            name: None,
            bytes: rom(),
        }),
        disks: std::array::from_fn(|i| {
            Some(save_state::SourceImage {
                name: None,
                bytes: vec![((i + 1) * 0x11) as u8; ADF_BYTES],
            })
        }),
    };
    let setup = MachineSetup {
        config: config::A500Config::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true; 4],
        rom: sources.rom.as_ref().unwrap().bytes.clone(),
        disks: sources
            .disks
            .each_ref()
            .map(|disk| disk.as_ref().map(|image| image.bytes.clone())),
    };
    let mut owner =
        MachineOwner::from_debugger(*Box::new(DebuggerSession::new()), gui::ViewMode::Developer);
    execute(
        &mut owner,
        HostCommand::Launch {
            disk_files: Default::default(),
            rom_name: None,
            disk_names: [None, None, None, None],
            setup,
            association: save_state::SaveAssociation::default(),
        },
    );
    assert!(owner
        .status()
        .drives
        .iter()
        .all(|drive| drive.connected && drive.inserted));
    let mounted_state = captured_state(&mut owner);
    // The owner exports the exact mounted state through its production codec.
    let HostValue::Snapshot(json) = execute(&mut owner, HostCommand::SaveSnapshot) else {
        panic!("Missing snapshot");
    };
    let mut session = DebuggerSession::new();
    session
        .load_state_from_json_with_sources(&json, sources.clone())
        .unwrap();
    assert_eq!(session.machine.save_state(), *mounted_state);
    assert!(session
        .machine
        .floppy
        .drives()
        .iter()
        .all(|drive| drive.disk_change_flip_flop));
    cia_write(&mut session, 0xbfd100, 0xff);
    cia_write(&mut session, 0xbfd300, 0xff);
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
        assert!(session.machine.memory_bus().write_custom_word(
            config::custom_reg::agnus::REGISTER_DSKPTH,
            0,
            "DMA"
        ));
        assert!(session.machine.memory_bus().write_custom_word(
            config::custom_reg::agnus::REGISTER_DSKPTL,
            0x2000,
            "DMA"
        ));
        assert!(session.machine.paula.set_dsksync(0x4489));
        assert!(session.machine.paula.set_adkcon(0x8500));
        assert!(session.machine.memory_bus().write_custom_word(
            config::custom_reg::agnus::REGISTER_DMACON,
            0x8210,
            "DMA"
        ));
        assert!(session.machine.paula.set_dsklen(0x8000 | 540));
        session.machine.step_cycles(3);
        assert!(session.machine.paula.set_dsklen(0x8000 | 540));
        session.machine.step_cycles(3);
        if drive == 0 {
            while session.machine.agnus.dskpt < 0x2040 {
                session.machine.step_cck();
            }
            // Advance into a partially received word before the file capture.
            while serde_json::to_value(&session.machine.paula.disk).unwrap()["word_bits"] == 0 {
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
            assert_eq!(session.machine.agnus.dskpt, 0x2000 + 540 * 2);
            assert_eq!(session.machine.paula.dsklen & 0x3fff, 0);
            assert_ne!(session.machine.paula.intreqr_debug() & 0x02, 0);
            assert_eq!(session.machine.save_state(), restored.machine.save_state());
        } else {
            finish(&mut session);
        }
        let long = |address| {
            (u32::from(
                session
                    .machine
                    .physical_memory
                    .read_chip_word_debug(address),
            ) << 16)
                | u32::from(
                    session
                        .machine
                        .physical_memory
                        .read_chip_word_debug(address + 2),
                )
        };
        // WORDSYNC starts after the first sync word, so the second one is transferred.
        assert_eq!(
            session.machine.physical_memory.read_chip_word_debug(0x2000),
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
    let mut owner =
        MachineOwner::from_debugger(*Box::new(DebuggerSession::new()), gui::ViewMode::Developer);
    execute(
        &mut owner,
        HostCommand::Launch {
            disk_files: Default::default(),
            rom_name: None,
            disk_names: [None, None, None, None],
            setup: MachineSetup {
                config: config::A500Config::default(),
                ports: [DeviceKind::Mouse, DeviceKind::Joystick],
                drives: [true, false, false, false],
                rom: rom(),
                disks: std::array::from_fn(|_| None),
            },
            association: save_state::SaveAssociation {
                game_id: Some("current".into()),
                mounted: [None, None, None, None],
            },
        },
    );
    execute(&mut owner, HostCommand::Reset);
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: gui::EditRegister::D(7),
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
                start: false,
                media: gui::host_commands::RestoreMedia::default(),
                json: before.clone(),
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
        let before = save_state::SaveState::from_json(&before).unwrap();
        let mut after = save_state::SaveState::from_json(&after).unwrap();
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
    let mut owner =
        MachineOwner::from_debugger(*Box::new(DebuggerSession::new()), gui::ViewMode::Developer);
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            start: false,
            media: gui::host_commands::RestoreMedia::default(),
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
    let HostValue::Snapshot(json) = execute(&mut owner, HostCommand::SaveSnapshot) else {
        panic!("snapshot");
    };
    let restored = save_state::SaveState::from_json(&json).unwrap();
    assert_eq!(restored.header.association, saved.header.association);
    let mut expected = session.machine.save_state();
    let restored = restored
        .restore(&save_state::MediaSources::default())
        .unwrap();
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
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    save_state::launch::mount(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&vec![0; 901120]),
    )
    .unwrap();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    save_state::launch::mount(&mut session.machine, &mut session.sources, 0, None).unwrap();
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(session.machine.floppy.take_activity(), [false; 4]);
    assert!(session.machine.floppy.drive(0).selected);
    assert!(session.machine.floppy.drive(0).motor_on);
}

#[cfg(not(target_arch = "wasm32"))]
mod named_start_state {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{kittest::Queryable, Harness};
    use gui::game_library::{persist_quicksave, GameLibrary};
    use gui::player::PlayerScreen;
    use gui::{EmulatorApp, ViewMode};
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    #[test]
    fn promoted_quicksave_rebuilds_tracks_from_the_current_library_file() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let directory = root.join("game");
        let disks = directory.join("disks");
        fs::create_dir_all(&disks).unwrap();
        fs::write(root.join("kick.rom"), rom()).unwrap();
        let original = disks.join("written.adf");
        let original_adf = vec![0x11; ADF_BYTES];
        fs::write(&original, &original_adf).unwrap();
        let external_copy = root.join("written.adf");
        fs::write(&external_copy, &original_adf).unwrap();
        fs::write(disks.join("startup.adf"), vec![0x22; ADF_BYTES]).unwrap();
        fs::write(
            directory.join("game.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": "game", "title": "Disk game", "configuration": "standard",
                "disks": [
                    {"id": "startup", "filename": "startup.adf"},
                    {"id": "written", "filename": "written.adf"}
                ],
                "mounted": ["startup", null, null, null]
            }))
            .unwrap(),
        )
        .unwrap();
        let game = GameLibrary::discover(root).unwrap().games.remove(0);

        let mut owner = owner_with_latched_motors();
        let mut initial = saved_machine(&mut owner).document;
        initial.header.association.game_id = Some("game".into());
        let ports = owner.status().ports;
        execute(
            &mut owner,
            HostCommand::RestorePlayer {
                json: initial.to_json().unwrap(),
                media: RestoreMedia::default(),
                game_id: Some("game".into()),
                ports,
                resume: false,
                start: false,
            },
        );
        execute(&mut owner, file_mount(0, "written", &original));
        execute(&mut owner, read_only(0, false));
        guest_write(&mut owner, 0, WRITE_WORDS);
        assert_eq!(guest_read_marker(&mut owner, 0), WRITE_WORDS[2..]);
        let saved = saved_machine(&mut owner);
        assert_eq!(
            tracks_match_adf(&saved.state.floppy.drives[0], &original_adf),
            Some(false)
        );
        let json = saved.document.to_json().unwrap();
        let quicksave = persist_quicksave(&game, &json).unwrap();
        let document: serde_json::Value =
            serde_json::from_slice(&fs::read(&quicksave).unwrap()).unwrap();
        assert_eq!(
            document["state"]["floppy"]["drives"][0]["track_data"],
            serde_json::json!({"locator": "written"})
        );

        let mut app = player_app(root);
        app.start_library_game(game, None, false);
        crate::common::command(&mut app, HostCommand::Pause);
        assert_eq!(app.player.mounted[0].as_deref(), Some("startup"));
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 1000.0))
            .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
        crate::common::settle_harness(&mut h);
        click(&mut h, "Library");
        click(&mut h, "Disk game");
        click(&mut h, "Add to start states");
        h.get_by_role_and_label(Role::TextInput, "Start state name")
            .set_text_value_accesskit("Written media");
        crate::common::settle_harness(&mut h);
        click(&mut h, "Add start state");
        let named_game = GameLibrary::discover(root).unwrap().games.remove(0);
        let [entry] = named_game.manifest.start_states.as_slice() else {
            panic!("Expected one promoted start state");
        };
        assert_eq!(entry.name, "Written media");
        let promoted = directory
            .join("initial_states")
            .join(&entry.id)
            .with_extension("json");
        assert_eq!(fs::read(&promoted).unwrap(), json.as_bytes());
        assert_eq!(fs::read(&original).unwrap(), original_adf);
        write_at_index(&mut owner, &[0x84; 512]);
        let mut current = original_adf.clone();
        current[..512].fill(0x84);
        assert_eq!(fs::read(&original).unwrap(), current);
        fs::remove_file(&original).unwrap();

        let generation = h.state().host.status.generation;
        click(&mut h, "Load Written media");
        crate::common::wait_harness(&mut h, |app| app.file_error.is_some());
        assert_eq!(h.state().host.status.generation, generation);
        assert_eq!(h.state().player.mounted[0].as_deref(), Some("startup"));
        assert!(!original.exists());
        click(&mut h, "Close");
        fs::write(&original, &current).unwrap();

        let generation = h.state().host.status.generation;
        click(&mut h, "Load Written media");
        crate::common::wait_harness(&mut h, |app| {
            app.host.status.generation > generation && app.host.status.cck > saved.state.cck
        });
        assert!(h.state().file_error.is_none());
        assert!(h.state().host.status.running);
        assert_eq!(h.state().player.mounted[0].as_deref(), Some("written"));
        click(&mut h, "Pause");
        crate::common::wait_harness(&mut h, |app| !app.host.status.running);
        let restored = crate::common::snapshot(h.state_mut());
        assert_eq!(
            tracks_match_adf(&restored.floppy.drives[0], &current),
            Some(true)
        );
        let mut probe = Box::new(DebuggerSession::new());
        probe.load_state(&restored);
        let mut probe = MachineOwner::from_debugger(*probe, gui::ViewMode::Developer);
        assert_eq!(guest_read_sector_zero(&mut probe, 0), [0x8484_8484; 128]);
        assert_eq!(guest_read_marker(&mut probe, 0), [0; 6]);
        assert_eq!(fs::read(&quicksave).unwrap(), json.as_bytes());
        assert_eq!(fs::read(&promoted).unwrap(), json.as_bytes());
        assert_eq!(fs::read(&original).unwrap(), current);
        assert_eq!(fs::read(&external_copy).unwrap(), original_adf);

        let generation = h.state().host.status.generation;
        click(&mut h, "Reset");
        crate::common::wait_harness(&mut h, |app| app.host.status.generation > generation);
        assert_eq!(h.state().player.mounted[0].as_deref(), Some("startup"));
        assert!(h.state().host.status.running);
    }

    fn player_app(root: &Path) -> EmulatorApp {
        let mut app = EmulatorApp::default();
        app.set_view_mode(ViewMode::ScreenOnly);
        app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
        app.player.catalog.configurations[0].launch.drives = [true, true, true, false];
        let mut contents = serde_json::to_value(&app.player.catalog).unwrap();
        contents.as_object_mut().unwrap().remove("selected");
        fs::write(root.join("configurations.json"), contents.to_string()).unwrap();
        app.player.desktop.library_root = Some(root.to_path_buf());
        app.player.desktop.library = GameLibrary::discover(root).unwrap();
        app.player.screen = PlayerScreen::Library;
        app
    }

    fn click(h: &mut Harness<'_, EmulatorApp>, label: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.query_by_label(label).is_none() {
            assert!(Instant::now() < deadline, "Missing control {label}");
            h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
        h.get_by_label(label).click_accesskit();
        crate::common::settle_harness(h);
    }
}
