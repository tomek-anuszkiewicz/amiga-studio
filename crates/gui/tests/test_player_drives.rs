#![allow(clippy::unwrap_used, clippy::panic)]
#[cfg(not(target_arch = "wasm32"))]
mod common;

#[cfg(not(target_arch = "wasm32"))]
#[path = "player_drives/extended_copy.rs"]
mod extended_copy;

#[cfg(not(target_arch = "wasm32"))]
#[path = "player_drives/external_adf.rs"]
mod external_adf;

use debugger::DebuggerSession;
use gui::host_commands::{
    DiskFile, GameStartup, HostCommand, HostReply, HostRequest, HostValue, RestoreMedia,
};
use gui::host_owner::MachineOwner;
use gui::host_video::VideoExchange;
use gui::EditRegister;
use physical_memory::{AddressBus, BusResult};
use save_state::launch::{DeviceKind, MachineSetup, StartupDisk};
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
    owner_with_latched_motors_for([true, true, true, false])
}

fn owner_with_latched_motors_for(connections: [bool; 4]) -> MachineOwner {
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
    MachineOwner::from_debugger(*session, gui::ViewMode::Developer)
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
        let HostValue::Cpu(cpu) = execute(owner, HostCommand::ReadCpu) else {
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
        HostCommand::WriteMemory {
            address: 0x10000,
            bytes: program,
            restart_instruction: false,
        },
    );
    execute(
        owner,
        HostCommand::SetRegister {
            register: EditRegister::PC,
            value: 0x10000,
        },
    );
}

fn run_field(owner: &mut MachineOwner, exchange: &VideoExchange, tick: &mut u32) {
    execute(owner, HostCommand::StepField);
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
        HostCommand::WriteMemory {
            address: 0x2000,
            bytes: words.into_iter().flat_map(u16::to_be_bytes).collect(),
            restart_instruction: false,
        },
    );
    guest_dma(owner, drive, 0x2000, 0xc008, WRITTEN_SYNC, 1);
}

fn guest_read(owner: &mut MachineOwner, drive: usize, sync: u16, word_count: u16) -> Vec<u16> {
    let length = usize::from(word_count) * 2;
    let mut destination = vec![0; length];
    destination.extend(0xdeadu16.to_be_bytes());
    execute(
        owner,
        HostCommand::WriteMemory {
            address: 0x4000,
            bytes: destination,
            restart_instruction: false,
        },
    );
    let fields = 11.max(usize::from(word_count).div_ceil(600) + 2);
    guest_dma(owner, drive, 0x4000, 0x8000 | word_count, sync, fields);
    let mut bytes = Vec::new();
    for offset in (0..length + 2).step_by(gui::host_commands::MAX_INSPECTION_BYTES) {
        let HostValue::Memory { bytes: block, .. } = execute(
            owner,
            HostCommand::ReadMemory {
                address: 0x4000 + offset as u32,
                length: (length + 2 - offset).min(gui::host_commands::MAX_INSPECTION_BYTES),
            },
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
    let HostValue::Cpu(cpu) = execute(owner, HostCommand::ReadCpu) else {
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

fn write_at_index(owner: &mut MachineOwner, data: &[u8; 512]) {
    write_drive_at_index(owner, 0, data);
}

fn write_drive_at_index(owner: &mut MachineOwner, drive: usize, data: &[u8; 512]) {
    use config::custom_reg::{agnus, paula};
    let sector = sector_zero(data, 0x1234_5678);
    let length = 0xc000 | sector.len() as u16 / 2;
    execute(
        owner,
        HostCommand::WriteMemory {
            address: 0x2000,
            bytes: sector,
            restart_instruction: false,
        },
    );
    let select = 0x7f & !(1 << (drive + 3));
    let mut program = vec![
        0x13, 0xfc, 0, select, 0x00, 0xbf, 0xd1, 0x00, // Select drive, lower head.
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
    let done = 0x10000 + program.len() as u32;
    program.extend([0x60, 0xfe]);
    load_guest_program(owner, program);
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    let mut tick = 0;
    for fields in 0..=38 {
        run_field(owner, &exchange, &mut tick);
        let HostValue::Cpu(cpu) = execute(owner, HostCommand::ReadCpu) else {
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
        reset.floppy.drives[2].tracks_match_adf(&fs::read(&paths[1]).unwrap()),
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
        loaded.floppy.drives[0].tracks_match_adf(&fs::read(&paths[0]).unwrap()),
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
fn checked_drive_rejects_guest_dma_and_writable_adf_is_updated_before_ejection() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.adf");
    let second_path = directory.path().join("second.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    fs::write(&second_path, vec![0x22; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "original", &path));
    execute(&mut owner, file_mount(1, "second", &second_path));
    execute(&mut owner, read_only(1, false));
    let tracks = raw_tracks(&captured_state(&mut owner), 0);
    let mut data = [0xa5; 512];
    data[510..].copy_from_slice(&[0x3e, 0x7d]);

    write_at_index(&mut owner, &data);
    let blocked = captured_state(&mut owner);
    assert_eq!(blocked.cia_a.pins.port_a_input & 8, 0);
    assert_eq!(raw_tracks(&blocked, 0), tracks);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(guest_read_adf_payload(&mut owner, 0), [0x1111_1111; 128]);

    execute(&mut owner, read_only(0, false));
    write_at_index(&mut owner, &data);
    let written = captured_state(&mut owner);
    assert_eq!(written.cia_a.pins.port_a_input & 8, 8);
    assert_ne!(raw_tracks(&written, 0), tracks);
    let mut expected = original;
    expected[..512].copy_from_slice(&data);
    assert_eq!(fs::read(&path).unwrap(), expected);
    assert!(!owner.status().drives[0].write_failed);

    let rejected = request(
        &mut owner,
        file_mount(0, "missing", &directory.path().join("missing.adf")),
    );
    assert!(rejected.value.unwrap_err().contains("DF0"));
    assert!(!rejected.status.drives[0].read_only && !rejected.status.drives[1].read_only);
    assert_eq!(
        captured_state(&mut owner).floppy.drives,
        written.floppy.drives
    );
    execute(&mut owner, HostCommand::ResetWarm);
    assert!(!owner.status().drives[0].read_only && !owner.status().drives[1].read_only);

    mount(&mut owner, 0, None, None);
    assert!(owner.status().drives[0].read_only);
    assert!(!owner.status().drives[1].read_only);
    assert!(captured_state(&mut owner).floppy.drives[0]
        .tracks()
        .is_none());
    execute(&mut owner, file_mount(2, "original-moved", &path));
    assert!(owner.status().drives[2].read_only);
    assert_eq!(
        captured_state(&mut owner).floppy.drives[2].tracks_match_adf(&expected),
        Some(true)
    );

    let mut fresh = owner_with_latched_motors();
    execute(&mut fresh, file_mount(0, "reopened", &path));
    assert_eq!(
        captured_state(&mut fresh).floppy.drives[0].tracks_match_adf(&expected),
        Some(true)
    );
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
            HostCommand::SetRegister {
                register: EditRegister::D(7),
                value: 0xb16b_00b5,
            },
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
fn manual_quick_load_rebuilds_tracks_from_current_sectors_and_restores_protection() {
    let directory = tempfile::tempdir().unwrap();
    let a = directory.path().join("a.adf");
    let b = directory.path().join("b.adf");
    let original_a = vec![0x11; ADF_BYTES];
    let original_b = vec![0x22; ADF_BYTES];
    fs::write(&a, &original_a).unwrap();
    fs::write(&b, &original_b).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "a", &a));
    execute(&mut owner, file_mount(1, "b", &b));
    execute(&mut owner, read_only(0, false));
    assert_eq!(
        owner.status().drives.map(|drive| drive.read_only),
        [false, true, true, true]
    );
    execute(
        &mut owner,
        HostCommand::SetRegister {
            register: EditRegister::D(7),
            value: 0x1234_5678,
        },
    );
    execute(
        &mut owner,
        HostCommand::WriteMemory {
            address: 0x3000,
            bytes: vec![0x12, 0x34],
            restart_instruction: false,
        },
    );
    let saved = captured_state(&mut owner);
    execute(&mut owner, HostCommand::QuickSave);

    write_at_index(&mut owner, &[0xa5; 512]);
    let mut current_a = original_a;
    current_a[..512].fill(0xa5);
    assert_eq!(fs::read(&a).unwrap(), current_a);
    guest_write(&mut owner, 0, WRITE_WORDS);
    assert!(
        guest_reads_raw_marker(&mut owner, 0),
        "DF0 did not contain the guest's raw recording before Quick Load"
    );
    execute(&mut owner, read_only(0, true));
    execute(&mut owner, read_only(1, false));
    let live = captured_state(&mut owner);
    assert!(live.cck > saved.cck);
    assert_ne!(
        live.floppy.drives[0].tracks(),
        saved.floppy.drives[0].tracks()
    );
    assert_eq!(fs::read(&a).unwrap(), current_a);

    current_a[512..1024].fill(0x96);
    fs::write(&a, &current_a).unwrap();
    for _ in 0..2 {
        let generation = owner.status().generation;
        let load = quick_load(&owner, &[("a", &a), ("b", &b)]);
        let reply = request(&mut owner, load);
        let HostValue::PlayerRestored(association) = reply.value.unwrap() else {
            panic!("Missing restored disk association");
        };
        assert_eq!(
            association.mounted,
            [Some("a".into()), Some("b".into()), None, None]
        );
        assert!(reply.status.running);
        assert_eq!(reply.status.generation, generation + 1);
        assert_eq!(
            reply.status.drives.map(|drive| drive.read_only),
            [false, true, true, true]
        );
        assert!(reply.status.drives[0].write_access && reply.status.drives[1].write_access);
        let restored = captured_state(&mut owner);
        assert_eq!(restored.cck, saved.cck);
        assert_eq!(restored.cpu, saved.cpu);
        assert_eq!(restored.physical_memory, saved.physical_memory);
        for drive in 0..2 {
            let restored_drive = &restored.floppy.drives[drive];
            assert_eq!(restored_drive.write_protected, drive == 1);
            assert_eq!(
                restored_drive.disk_change_flip_flop,
                saved.floppy.drives[drive].disk_change_flip_flop
            );
        }
        assert_eq!(fs::read(&a).unwrap(), current_a);
        assert_eq!(fs::read(&b).unwrap(), original_b);
        let exported = saved_machine(&mut owner);
        assert_eq!(exported.document.saved_drives()[0].locator, a.to_str());
        assert_eq!(exported.document.saved_drives()[1].locator, b.to_str());
        assert_eq!(exported.header.read_only, [false, true, true, true]);

        pause(&mut owner);
        let words = guest_read(&mut owner, 0, 0x4489, 6800);
        assert_eq!(decode_track_zero_sector(&words, 0), [0xa5a5_a5a5; 128]);
        assert_eq!(decode_track_zero_sector(&words, 1), [0x9696_9696; 128]);
        assert!(
            !contains_raw_marker(&words),
            "DF0 retained a raw-only recording"
        );
        assert_eq!(guest_disk_status(&mut owner, &[0x77]) & 8, 8);
        assert_eq!(guest_disk_status(&mut owner, &[0x6f]) & 8, 0);
    }

    let protected_tracks = captured_state(&mut owner);
    write_drive_at_index(&mut owner, 1, &[0xc3; 512]);
    let protected = captured_state(&mut owner);
    assert_eq!(protected.cia_a.pins.port_a_input & 8, 0);
    assert_eq!(
        protected.floppy.drives[1].tracks(),
        protected_tracks.floppy.drives[1].tracks()
    );
    assert_eq!(fs::read(&b).unwrap(), original_b);
    write_at_index(&mut owner, &[0x67; 512]);
    current_a[..512].fill(0x67);
    assert_eq!(fs::read(&a).unwrap(), current_a);
    assert_eq!(fs::read(&b).unwrap(), original_b);

    let writable = fs::metadata(&a).unwrap().permissions();
    let mut blocked = writable.clone();
    blocked.set_readonly(true);
    fs::set_permissions(&a, blocked).unwrap();
    let load = quick_load(&owner, &[("a", &a), ("b", &b)]);
    execute(&mut owner, load);
    let df0 = owner.status().drives[0];
    assert!(!df0.read_only && !df0.write_access);
    pause(&mut owner);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x6767_6767; 128]);
    let before = captured_state(&mut owner);
    write_at_index(&mut owner, &[0x81; 512]);
    assert_eq!(guest_disk_status(&mut owner, &[0x77]) & 8, 0);
    assert_eq!(
        captured_state(&mut owner).floppy.drives[0].tracks(),
        before.floppy.drives[0].tracks()
    );
    assert_eq!(fs::read(&a).unwrap(), current_a);
    fs::set_permissions(&a, writable).unwrap();
}

#[test]
fn manual_quick_load_finishes_a_partly_written_sector_on_the_saved_file() {
    use config::custom_reg::{agnus, paula};

    let directory = tempfile::tempdir().unwrap();
    let original_path = directory.path().join("original.adf");
    let live_path = directory.path().join("live.adf");
    let original = vec![0x11; ADF_BYTES];
    let live = vec![0x77; ADF_BYTES];
    fs::write(&original_path, &original).unwrap();
    fs::write(&live_path, &live).unwrap();

    let mut session = DebuggerSession::new();
    save_state::launch::install_rom(
        &mut session.machine,
        &mut session.sources,
        save_state::SourceImage {
            name: None,
            bytes: rom(),
        },
    )
    .unwrap();
    session.machine.physical_memory.map_chip_ram_to_low_memory();
    save_state::launch::mount_with_name(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&original),
        original_path.to_str(),
    )
    .unwrap();
    for (address, value) in [
        (0xbfd100, 0xff),
        (0xbfd300, 0xff),
        (0xbfd100, 0x7f),
        (0xbfd100, 0x77),
    ] {
        cia_write(&mut session, address, value);
    }
    session.machine.step_cycles(3);
    prepare_steady_read(&mut session, 0);

    // Place the machine at the start of a valid recording, ready for its first
    // DMA words. The owner runs the uninterrupted transfer through its usual
    // recording observer and file binding.
    let payload: [u8; 512] = std::array::from_fn(|i| (i as u8).wrapping_mul(37) ^ (i >> 6) as u8);
    let recording = sector_zero(&payload, 0x1234_5678);
    for (offset, bytes) in recording.chunks_exact(2).enumerate() {
        session.machine.physical_memory.write_chip_word_debug(
            0x2000 + 2 * offset as u32,
            u16::from_be_bytes([bytes[0], bytes[1]]),
        );
    }
    for (register, value) in [
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, 0x2000),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_ADKCON, 0x8500),
    ] {
        assert!(session
            .machine
            .memory_bus()
            .write_custom_word(register, value, "DMA"));
    }
    let length = 0xc000 | (recording.len() as u16 / 2);
    assert!(session.machine.paula.set_dsklen(length));
    session.machine.step_cycles(3);
    assert!(session.machine.paula.set_dsklen(length));
    session.machine.step_cycles(3);
    assert!(session.machine.paula.dma_active);

    let sources = &session.sources;
    let mut import = save_state::SaveState::capture(&session.machine, sources).unwrap();
    import.header.association.mounted[0] = Some("original".into());
    import.header.read_only[0] = false;
    let mut owner =
        MachineOwner::from_debugger(*Box::new(DebuggerSession::new()), gui::ViewMode::Developer);
    let ports = owner.status().ports;
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            json: import.to_json().unwrap(),
            media: RestoreMedia {
                roms: vec![sources.rom.clone().unwrap()],
                disk_files: vec![("original".into(), DiskFile::Native(original_path.clone()))],
                ..RestoreMedia::default()
            },
            game_id: None,
            ports,
            resume: false,
            start: false,
        },
    );
    load_guest_program(&mut owner, vec![0x60, 0xfe]);
    // At FAST rate this writes about 2,850 cells, spanning the header and
    // part of the payload. Some words still wait in Agnus and Paula.
    for _ in 0..20_000 {
        execute(&mut owner, HostCommand::StepCck);
    }
    let saved = captured_state(&mut owner);
    assert!(saved.paula.dma_active);
    assert!(!saved.floppy.pins.write_enable_high);
    assert!((0x2100..0x2300).contains(&saved.agnus.dskpt));
    assert_eq!(fs::read(&original_path).unwrap(), original);
    execute(&mut owner, HostCommand::QuickSave);

    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    run_field(&mut owner, &exchange, &mut 0);
    run_field(&mut owner, &exchange, &mut 0);
    let completed = captured_state(&mut owner);
    let mut recorded = original;
    recorded[..512].copy_from_slice(&payload);
    assert_eq!(fs::read(&original_path).unwrap(), recorded);
    assert!(!completed.paula.dma_active);
    assert!(completed.floppy.pins.write_enable_high);
    assert_eq!(completed.agnus.dskpt, 0x2440);
    assert_ne!(completed.paula.intreqr_debug() & 2, 0);

    // Keep the replacement mounted and make replay of the saved tail observable
    // even if the host were to write the sector back to the correct path.
    recorded[..512].fill(0x36);
    recorded[512..1024].fill(0x79);
    fs::write(&original_path, &recorded).unwrap();
    execute(&mut owner, file_mount(0, "live", &live_path));
    execute(&mut owner, read_only(0, false));
    for _ in 0..2 {
        fs::write(&original_path, &recorded).unwrap();
        let generation = owner.status().generation;
        let load = quick_load(
            &owner,
            &[("original", &original_path), ("live", &live_path)],
        );
        let HostValue::PlayerRestored(association) = execute(&mut owner, load) else {
            panic!("Missing restored disk association");
        };
        assert_eq!(association.mounted[0].as_deref(), Some("original"));
        assert_eq!(owner.status().generation, generation + 1);
        let restored = captured_state(&mut owner);
        assert_eq!(restored.cck, saved.cck);
        assert_eq!(restored.paula.dsklen, saved.paula.dsklen);
        assert_eq!(restored.paula.disk, saved.paula.disk);
        assert_eq!(restored.agnus.dskpt, saved.agnus.dskpt);
        assert_eq!(
            restored.floppy.drives[0].tracks_match_adf(&recorded),
            Some(false)
        );
        assert_eq!(fs::read(&original_path).unwrap(), recorded);
        // Pause finishes the current field. The uninterrupted path stepped two.
        pause(&mut owner);
        run_field(&mut owner, &exchange, &mut 0);
        let resumed = captured_state(&mut owner);
        assert_eq!(resumed.cck, completed.cck);
        assert_eq!(resumed.paula.disk.buffered_words(), 0);
        assert_eq!(completed.paula.disk.buffered_words(), 0);
        assert_eq!(resumed.paula.dsklen, completed.paula.dsklen);
        assert_eq!(resumed.agnus.dskpt, completed.agnus.dskpt);
        assert_eq!(
            resumed.paula.intreqr_debug() & 2,
            completed.paula.intreqr_debug() & 2
        );
        assert!(resumed.floppy.pins.write_enable_high);
        assert_ne!(
            resumed.floppy.drives[0].tracks(),
            restored.floppy.drives[0].tracks()
        );
        assert!(!owner.status().drives[0].write_failed);
        assert_eq!(fs::read(&live_path).unwrap(), live);
        let mut expected = recorded.clone();
        expected[..512].copy_from_slice(&payload);
        assert_eq!(fs::read(&original_path).unwrap(), expected);
    }

    assert_eq!(
        guest_read_sector_zero(&mut owner, 0),
        std::array::from_fn(|i| u32::from_be_bytes(payload[i * 4..i * 4 + 4].try_into().unwrap()))
    );
    write_at_index(&mut owner, &[0x42; 512]);
    recorded[..512].fill(0x42);
    assert_eq!(fs::read(&original_path).unwrap(), recorded);
    assert_eq!(fs::read(&live_path).unwrap(), live);
}

#[test]
fn native_file_restore_reads_current_named_path_even_when_an_old_copy_exists() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("SuperFrog 1.adf");
    let copies = directory.path().join("copies");
    fs::create_dir(&copies).unwrap();
    let copy = copies.join(path.file_name().unwrap());
    let original = vec![0x11; ADF_BYTES];
    fs::write(&path, &original).unwrap();
    fs::write(&copy, &original).unwrap();

    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "first", &path));
    execute(&mut owner, read_only(0, false));
    let saved = saved_machine(&mut owner);
    let json = saved.document.to_json().unwrap();
    let document: serde_json::Value = serde_json::from_str(&json).unwrap();
    let reference = &document["state"]["floppy"]["drives"][0]["track_data"];
    assert_eq!(
        reference,
        &serde_json::json!({"locator": path.to_str().unwrap()})
    );
    assert_eq!(saved.header.read_only, [false, true, true, true]);

    let mut current = original.clone();
    current[..512].fill(0xa5);
    write_at_index(&mut owner, &[0xa5; 512]);
    assert_eq!(fs::read(&path).unwrap(), current);
    let ports = owner.status().ports;
    let restore = |json: String, start| HostCommand::RestorePlayer {
        json,
        media: RestoreMedia {
            disks: vec![(
                "copy".into(),
                save_state::SourceImage {
                    name: Some("SuperFrog 1.adf".into()),
                    bytes: original.clone(),
                },
            )],
            disk_files: vec![
                ("first".into(), DiskFile::Native(path.clone())),
                ("copy".into(), DiskFile::Native(copy.clone())),
            ],
            ..RestoreMedia::default()
        },
        game_id: None,
        ports,
        resume: false,
        start,
    };
    execute(&mut owner, restore(json.clone(), true));
    assert_eq!(owner.status().cck, saved.state.cck);
    assert!(owner
        .status()
        .drives
        .into_iter()
        .all(|drive| drive.read_only));
    execute(&mut owner, restore(json.clone(), false));
    assert_eq!(
        owner.status().drives.map(|drive| drive.read_only),
        [false, true, true, true]
    );
    assert!(owner.status().drives[0].write_access);
    assert_eq!(
        captured_state(&mut owner).floppy.drives[0].tracks_match_adf(&current),
        Some(true)
    );
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0xa5a5_a5a5; 128]);
    assert_eq!(fs::read(&path).unwrap(), current);
    assert_eq!(fs::read(&copy).unwrap(), original);

    current[512..1024].fill(0x74);
    fs::write(&path, &current).unwrap();
    write_at_index(&mut owner, &[0x71; 512]);
    current[..512].fill(0x71);
    assert_eq!(fs::read(&path).unwrap(), current);
    let live = captured_state(&mut owner);
    let status = owner.status();

    fs::remove_file(&path).unwrap();
    let mut older = document;
    older["state"]["floppy"]["drives"][0]["track_data"] =
        serde_json::json!({"name": "SuperFrog 1.adf", "sha256": "0".repeat(64)});
    let rejected = request(&mut owner, restore(older.to_string(), false));
    assert!(rejected.value.unwrap_err().contains("unknown field `name`"));
    assert_eq!(rejected.status.generation, status.generation);
    assert_eq!(rejected.status.drives, status.drives);
    assert_eq!(captured_state(&mut owner), live);
    let mut verify_failure = |message: &str| {
        let rejected = request(&mut owner, restore(json.clone(), false));
        let error = rejected.value.unwrap_err();
        assert!(error.contains("DF0") && error.contains(message), "{error}");
        assert_eq!(rejected.status.generation, status.generation);
        assert_eq!(rejected.status.drives, status.drives);
        assert_eq!(captured_state(&mut owner), live);
        assert_eq!(fs::read(&copy).unwrap(), original);
    };
    verify_failure("SuperFrog 1.adf");
    assert!(!path.exists());
    fs::write(&path, b"short image").unwrap();
    verify_failure("length");
    assert_eq!(fs::read(&path).unwrap(), b"short image");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    verify_failure("SuperFrog 1.adf");
    assert!(path.is_dir());

    fs::remove_dir(&path).unwrap();
    let replacement = vec![0xb4; ADF_BYTES];
    fs::write(&path, &replacement).unwrap();
    execute(&mut owner, restore(json, false));
    assert_eq!(owner.status().generation, status.generation + 1);
    assert_eq!(guest_read_adf_payload(&mut owner, 0), [0xb4b4_b4b4; 128]);
    assert_eq!(fs::read(&path).unwrap(), replacement);
    assert_eq!(fs::read(&copy).unwrap(), original);
}

#[test]
fn a_recreated_source_path_cannot_receive_the_mounted_disks_pending_changes() {
    let directory = tempfile::tempdir().unwrap();
    let location = directory.path().join("disk.adf");
    let moved_file = directory.path().join("moved.adf");
    let original = vec![0x11; ADF_BYTES];
    let replacement = vec![0x72; ADF_BYTES];
    fs::write(&location, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "disk", &location));
    execute(&mut owner, read_only(0, false));
    execute(&mut owner, HostCommand::QuickSave);
    let saved = captured_state(&mut owner);
    fs::rename(&location, &moved_file).unwrap();
    fs::write(&location, &replacement).unwrap();
    write_at_index(&mut owner, &[0xa5; 512]);
    let failed = owner.status();
    assert!(failed.drives[0].write_failed);
    let before = captured_state(&mut owner);
    let load = quick_load(&owner, &[("disk", &location)]);
    let rejected = request(&mut owner, load);
    assert!(rejected.value.unwrap_err().contains("Retry or discard"));
    assert_eq!(rejected.status.generation, failed.generation);
    assert_eq!(rejected.status.drives, failed.drives);
    assert_eq!(rejected.status.running, failed.running);
    assert_eq!(captured_state(&mut owner), before);
    assert_eq!(fs::read(&location).unwrap(), replacement);
    assert_eq!(fs::read(&moved_file).unwrap(), original);
    let retry = request(&mut owner, HostCommand::RetryDiskWrite { drive: 0 });
    assert!(retry.value.unwrap_err().contains("replaced"));
    assert_eq!(fs::read(&location).unwrap(), replacement);
    assert_eq!(fs::read(&moved_file).unwrap(), original);
    execute(&mut owner, HostCommand::DiscardDiskWrite { drive: 0 });
    let load = quick_load(&owner, &[("disk", &location)]);
    execute(&mut owner, load);
    assert_eq!(owner.status().generation, failed.generation + 1);
    assert_eq!(captured_state(&mut owner).cck, saved.cck);
    assert!(!owner.status().drives[0].read_only);
    assert!(!owner.status().drives[0].write_failed);
    pause(&mut owner);
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x7272_7272; 128]);
    assert_eq!(fs::read(&location).unwrap(), replacement);
    assert_eq!(fs::read(&moved_file).unwrap(), original);
    mount(&mut owner, 0, None, None);
    execute(&mut owner, file_mount(0, "disk", &location));
    assert!(owner.status().drives[0].read_only);
    assert_eq!(
        captured_state(&mut owner).floppy.drives[0].tracks_match_adf(&replacement),
        Some(true)
    );
}

#[test]
fn renaming_an_active_game_preserves_a_pending_write_for_the_same_adf() {
    let directory = tempfile::tempdir().unwrap();
    let old_directory = directory.path().join("old");
    let new_directory = directory.path().join("new");
    fs::create_dir(&old_directory).unwrap();
    let old_path = old_directory.join("disk.adf");
    let new_path = new_directory.join("disk.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&old_path, &original).unwrap();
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
    execute(&mut owner, file_mount(0, "disk", &old_path));
    execute(&mut owner, read_only(0, false));
    fs::rename(&old_directory, &new_directory).unwrap();

    let data = [0x67; 512];
    write_at_index(&mut owner, &data);
    assert!(owner.status().drives[0].write_failed);
    let changed = captured_state(&mut owner);
    assert_eq!(fs::read(&new_path).unwrap(), original);
    execute(
        &mut owner,
        HostCommand::RelocateLibraryDisks {
            game_id: "game".into(),
            disk_files: vec![("disk".into(), DiskFile::Native(new_path.clone()))],
        },
    );
    assert!(owner.status().drives[0].write_failed);
    assert_eq!(captured_state(&mut owner), changed);
    execute(&mut owner, HostCommand::RetryDiskWrite { drive: 0 });
    let mut expected = original;
    expected[..512].copy_from_slice(&data);
    assert_eq!(fs::read(&new_path).unwrap(), expected);
    mount(&mut owner, 0, None, None);
    mount(&mut owner, 1, Some("disk"), None);
    assert!(owner.status().drives[1].read_only);
    assert_eq!(
        captured_state(&mut owner).floppy.drives[1].tracks_match_adf(&expected),
        Some(true)
    );
}

#[test]
fn manual_quick_load_restores_saved_drives_after_swap_eject_and_file_import() {
    use config::{A500Config, VideoStandard};

    let directory = tempfile::tempdir().unwrap();
    let [a, b, c] = ["a.adf", "b.adf", "c.adf"].map(|name| directory.path().join(name));
    for (path, fill) in [(&a, 0x11), (&b, 0x22), (&c, 0x33)] {
        fs::write(path, vec![fill; ADF_BYTES]).unwrap();
    }
    let saved_buffer = save_state::SourceImage {
        name: Some("saved-buffer.adf".into()),
        bytes: vec![0x44; ADF_BYTES],
    };
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "a", &a));
    execute(&mut owner, read_only(0, false));
    execute(
        &mut owner,
        HostCommand::MountDisk {
            file: None,
            name: saved_buffer.name.clone(),
            drive: 2,
            disk_id: Some("saved-buffer".into()),
            bytes: Some(saved_buffer.bytes.clone()),
        },
    );
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]) & 4, 4);
    let saved = captured_state(&mut owner);
    execute(&mut owner, HostCommand::QuickSave);
    let ports = owner.status().ports;
    let restore = || HostCommand::QuickLoad {
        ports,
        media: RestoreMedia {
            disks: vec![("saved-buffer".into(), saved_buffer.clone())],
            disk_files: vec![("a".into(), DiskFile::Native(a.clone()))],
            ..RestoreMedia::default()
        },
    };
    let expected_ids: [Option<String>; 4] =
        [Some("a".into()), None, Some("saved-buffer".into()), None];
    let check_restore = |owner: &mut MachineOwner| {
        let generation = owner.status().generation;
        let HostValue::PlayerRestored(association) = execute(owner, restore()) else {
            panic!("Missing restored disk association");
        };
        let status = owner.status();
        assert_eq!(status.generation, generation + 1);
        assert!(status.running);
        assert_eq!(association.mounted, expected_ids);
        assert_eq!(
            status.drives.map(|drive| drive.connected),
            [true, true, true, false]
        );
        assert_eq!(
            status.drives.map(|drive| drive.inserted),
            [true, false, true, false]
        );
        assert_eq!(
            status.drives.map(|drive| drive.read_only),
            [false, true, true, true]
        );
        assert_eq!(
            status.drives.map(|drive| drive.write_access),
            [true, false, false, false]
        );
        let restored = captured_state(owner);
        assert_eq!(restored.config.video_standard(), VideoStandard::Pal);
        assert_eq!(restored.cck, saved.cck);
        assert_eq!(restored.cpu, saved.cpu);
        assert_eq!(restored.physical_memory, saved.physical_memory);
        for drive in 0..4 {
            assert_eq!(
                restored.floppy.drives[drive].with_tracks(()),
                saved.floppy.drives[drive].with_tracks(()),
                "DF{drive} saved mechanics and media sense"
            );
        }
        assert_eq!(restored.floppy.pins, saved.floppy.pins);
        assert_eq!(
            restored.cia_a.pins.port_a_input,
            saved.cia_a.pins.port_a_input
        );
        assert_eq!(
            restored.cia_b.pins.port_b_input,
            saved.cia_b.pins.port_b_input
        );

        let exported = saved_machine(owner);
        let drives = exported.document.saved_drives();
        assert_eq!(exported.header.association.mounted, expected_ids);
        assert_eq!(drives[0].locator, a.to_str());
        assert!(!drives[1].inserted);
        assert_eq!(drives[2].locator, Some("saved-buffer.adf"));
        assert!(!drives[3].inserted);
        assert!(exported.document.rom_matches(&rom()));
        let json: serde_json::Value =
            serde_json::from_str(&exported.document.to_json().unwrap()).unwrap();
        assert_eq!(
            json["state"]["physical_memory"]["kickstart_rom"]["name"],
            "pal.rom"
        );

        pause(owner);
        assert_eq!(guest_read_sector_zero(owner, 0), [0x1919_1919; 128]);
        assert_eq!(guest_read_sector_zero(owner, 2), [0x4444_4444; 128]);
    };

    execute(&mut owner, file_mount(0, "b", &b));
    mount(&mut owner, 1, Some("temporary"), Some(0x12));
    assert!(owner.status().drives[1].inserted);
    assert_eq!(guest_disk_status(&mut owner, &[0x77]) & 4, 0);
    let mut current_a = vec![0x11; ADF_BYTES];
    current_a[..512].fill(0x19);
    fs::write(&a, &current_a).unwrap();
    check_restore(&mut owner);

    mount(&mut owner, 0, None, None);
    assert!(!owner.status().drives[0].inserted);
    check_restore(&mut owner);

    let mut replacement =
        DebuggerSession::from_config(A500Config::standard_1mb(VideoStandard::Ntsc));
    let mut replacement_rom = rom();
    replacement_rom[0x200] = 0x98;
    save_state::launch::install_rom(
        &mut replacement.machine,
        &mut replacement.sources,
        save_state::SourceImage {
            name: None,
            bytes: replacement_rom.clone(),
        },
    )
    .unwrap();
    replacement
        .machine
        .floppy
        .set_connections([true, true, false, true])
        .unwrap();
    for (drive, fill) in [(0, 0x22), (1, 0x66), (3, 0x33)] {
        save_state::launch::mount(
            &mut replacement.machine,
            &mut replacement.sources,
            drive,
            Some(&vec![fill; ADF_BYTES]),
        )
        .unwrap();
    }
    replacement.sources.name_images(
        Some("ntsc.rom".into()),
        [
            Some(b.to_str().unwrap().into()),
            Some("buffer.adf".into()),
            None,
            Some(c.to_str().unwrap().into()),
        ],
    );
    let sources = &replacement.sources;
    let mut import = save_state::SaveState::capture(&replacement.machine, sources).unwrap();
    import.header.association.mounted = [
        Some("b".into()),
        Some("buffer".into()),
        None,
        Some("c".into()),
    ];
    import.header.read_only = [true, false, false, false];
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            start: false,
            media: RestoreMedia {
                roms: vec![sources.rom.clone().unwrap()],
                disks: vec![("buffer".into(), sources.disks[1].clone().unwrap())],
                disk_files: vec![
                    ("b".into(), DiskFile::Native(b.clone())),
                    ("c".into(), DiskFile::Native(c.clone())),
                ],
                ..RestoreMedia::default()
            },
            json: import.to_json().unwrap(),
            game_id: None,
            ports,
            resume: false,
        },
    );
    let live = captured_state(&mut owner);
    assert_eq!(live.config.video_standard(), VideoStandard::Ntsc);
    assert_eq!(live.physical_memory.kickstart_rom(), replacement_rom);
    assert!(owner.status().has_quicksave);
    assert_eq!(
        owner.status().drives.map(|drive| drive.connected),
        [true, true, false, true]
    );
    assert!(!owner.status().running);
    check_restore(&mut owner);

    assert!(request(&mut owner, read_only(2, false)).value.is_err());
    write_at_index(&mut owner, &[0x58; 512]);
    current_a[..512].fill(0x58);
    assert_eq!(fs::read(&a).unwrap(), current_a);
    assert_eq!(fs::read(&b).unwrap(), vec![0x22; ADF_BYTES]);
    assert_eq!(fs::read(&c).unwrap(), vec![0x33; ADF_BYTES]);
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
        HostCommand::SetRegister {
            register: EditRegister::D(7),
            value: 0x9876_5432,
        },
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
        assert!(session.machine.floppy.drive(drive).selected);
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
        HostCommand::SetRegister {
            register: gui::EditRegister::D(7),
            value: 0x12345678,
        },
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
fn mounting_and_ejecting_while_selected_refreshes_only_transfer_eligibility() {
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
    let baseline = session.machine.paula.disk_activity.sequences;
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(session.machine.paula.disk_activity.sequences, baseline);
    save_state::launch::mount(
        &mut session.machine,
        &mut session.sources,
        0,
        Some(&vec![0; 901120]),
    )
    .unwrap();
    assert_eq!(session.machine.paula.disk_activity.sequences, baseline);
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(
        session.machine.paula.disk_activity.sequences[0],
        baseline[0] + 1
    );
    save_state::launch::mount(&mut session.machine, &mut session.sources, 0, None).unwrap();
    session.machine.paula.dskbytr = 0x8001;
    session.machine.paula.read_dskbytr();
    assert_eq!(
        session.machine.paula.disk_activity.sequences[0],
        baseline[0] + 1
    );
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

    const SUBPROCESS_LIBRARY: &str = "AMIGA_TEST_WRITTEN_ADF_LIBRARY";
    const LIBRARY_WRITE_TEST: &str =
        "named_start_state::library_guest_updates_only_the_imported_copy_and_a_fresh_process_reads_it";
    const LIBRARY_READBACK_COMPLETE: u8 = 0x2a;
    const LIBRARY_PAYLOAD: [u8; 512] = {
        let mut sector = [0x6d; 512];
        sector[510] = 0xe1;
        sector[511] = 0xf8;
        sector
    };

    fn library_recording_rom() -> Vec<u8> {
        use config::custom_reg::{agnus, paula};

        fn immediate(program: &mut Vec<u8>, opcode: u16, value: u16, address: u32) {
            program.extend(opcode.to_be_bytes());
            program.extend(value.to_be_bytes());
            program.extend(address.to_be_bytes());
        }

        fn custom(program: &mut Vec<u8>, register: u16, value: u16) {
            immediate(program, 0x33fc, value, 0xdff000 + u32::from(register));
        }

        fn wait_bit(program: &mut Vec<u8>, address: u32, bit: u16, branch: u16) {
            immediate(program, 0x0839, bit, address);
            program.extend((branch | 0xf6).to_be_bytes());
        }

        fn wait_index(program: &mut Vec<u8>) {
            wait_bit(program, 0xbfdd00, 4, 0x6700);
        }

        fn wait_dma(program: &mut Vec<u8>) {
            // Move INTREQR to D2, then poll DSKBLK.
            program.extend([
                0x34, 0x39, 0x00, 0xdf, 0xf0, 0x1e, 0x08, 0x02, 0x00, 0x01, 0x67, 0xf4,
            ]);
        }

        fn arm(program: &mut Vec<u8>, length: u16) {
            custom(program, paula::REGISTER_DSKLEN, length);
            custom(program, paula::REGISTER_DSKLEN, length);
        }

        let mut program = vec![0x46, 0xfc, 0x27, 0x00]; // Mask interrupts.
        for (register, value) in [
            (0xbfe001, 0xfe),
            (0xbfe201, 1), // Release ROM overlay.
            (0xbfd100, 0xff),
            (0xbfd300, 0xff), // Configure drive controls.
            (0xbfd100, 0x7f),
            (0xbfd100, 0x77), // Latch the motor on DF0.
        ] {
            immediate(&mut program, 0x13fc, value, register);
        }
        let raw = sector_zero(&LIBRARY_PAYLOAD, 0x1234_5678);
        for (index, word) in raw.chunks_exact(2).enumerate() {
            immediate(
                &mut program,
                0x33fc,
                u16::from_be_bytes(word.try_into().unwrap()),
                0x2000 + index as u32 * 2,
            );
        }
        program.extend([0x70, 0x01]); // Waiting for READY.
        wait_bit(&mut program, 0xbfe001, 5, 0x6600); // READY low.
        program.extend([0x72, 0x00, 0x12, 0x39, 0x00, 0xbf, 0xe0, 0x01]); // CIA-A PA in D1.
        for (register, value) in [
            (paula::REGISTER_DSKLEN, 0),
            (agnus::REGISTER_DSKPTH, 0),
            (agnus::REGISTER_DSKPTL, 0x2000),
            (paula::REGISTER_DSKSYNC, 0x4489),
            (paula::REGISTER_ADKCON, 0x8500),
            (agnus::REGISTER_DMACON, 0x8210),
        ] {
            custom(&mut program, register, value);
        }
        program.extend([0x70, 0x02]); // Waiting for the write index.
        wait_index(&mut program); // Drain a previously latched INDEX if present.
        wait_index(&mut program);
        arm(&mut program, 0xc000 | (raw.len() as u16 / 2));
        program.extend([0x70, 0x03]); // Write DMA armed.
        wait_dma(&mut program);
        program.extend([0x70, 0x04]); // Write DMA finished.
        wait_index(&mut program); // Allow Paula's final FIFO words to reach the drive.
        custom(&mut program, paula::REGISTER_INTREQ, 0x1002);
        custom(&mut program, paula::REGISTER_DSKLEN, 0);
        custom(&mut program, agnus::REGISTER_DSKPTL, 0x5000);
        wait_index(&mut program);
        arm(&mut program, 0x8000 | ADF_SECTOR_READ_WORDS);
        program.extend([0x70, 0x05]); // Read DMA armed.
        wait_dma(&mut program);
        program.extend([0x70, LIBRARY_READBACK_COMPLETE, 0x60, 0xfe]); // Readback complete.
        let mut image = rom();
        image[0x100..0x100 + program.len()].copy_from_slice(&program);
        image
    }

    fn library_dma_timeout(
        app: &mut EmulatorApp,
        phase: &str,
        reason: &str,
        cck: u64,
        marker: u32,
    ) -> ! {
        use gui::host_commands::HostObservation;

        let reply =
            crate::common::idle_command(app, HostCommand::Observe(HostObservation::MachineState));
        let Ok(HostValue::MachineState(state)) = reply.value else {
            panic!(
                "{phase}: {reason} (last poll CCK {cck}, marker {marker:#04x}): {:?}",
                reply.value
            );
        };
        let cpu = &state.cpu;
        let drive = &state.floppy.drives[0];
        let paula = &state.paula;
        panic!(
            "{phase}: {reason} (last poll CCK {cck}, marker {marker:#04x}). \
             Snapshot CCK {}, PC {:#08x}, instruction at {:#08x} = {:#06x}, D0={:#04x}, D1={:#04x}, D2={:#06x}. \
             DF0 inserted={} selected={} motor={} ready={} protected={} cylinder={} side={}. \
             CIA-A PA={:#04x}, CIA-B PB={:#04x} ICR={:#04x}. \
             Paula INTREQ={:#06x} DSKLEN={:#06x} DSKBYTR={:#06x} active={} write gate={} FIFO words={}. \
             Agnus DSKPT={:#08x}.",
            state.cck, cpu.pc(), cpu.instruction_pc(), cpu.ir(), cpu.d_long(0), cpu.d_long(1), cpu.d_long(2),
            drive.disk_inserted, drive.selected, drive.motor_on, drive.is_ready(), drive.write_protected,
            drive.cylinder, drive.side, state.cia_a.pra(), state.cia_b.port_b_output_pins(), state.cia_b.icr_debug(),
            paula.interrupts.intreq, paula.dsklen, paula.dskbytr, paula.dma_active, paula.pins.disk_write_enable,
            paula.disk.buffered_words(), state.agnus.dskpt,
        );
    }

    fn assert_library_bytes(actual: &[u8], expected: &[u8], description: &str) {
        assert_eq!(actual.len(), expected.len(), "{description}: byte count");
        if let Some((offset, (actual, expected))) = actual
            .iter()
            .zip(expected)
            .enumerate()
            .find(|(_, (actual, expected))| actual != expected)
        {
            panic!("{description}: byte {offset:#x} was {actual:#04x}, expected {expected:#04x}");
        }
    }

    fn assert_library_dma_readback(
        app: &mut EmulatorApp,
        phase: &str,
        read_only: bool,
        expected: &[u8],
    ) {
        use gui::host_commands::HostObservation;

        // Boot and Reset start the CCK counter at zero. The floppy design allows
        // 500 ms to reach READY and 200 ms per revolution. Two guest seconds cover
        // four INDEX waits, a revolution to find sector sync, and both transfers.
        let guest_cck_limit = 2 * u64::from(config::VideoStandard::Pal.color_clock_hz());
        let host_deadline = Instant::now() + Duration::from_secs(60);
        loop {
            // The running owner needs the pending frame consumed to keep advancing.
            app.host
                .runtime
                .as_mut()
                .unwrap()
                .try_consume(|_, _, _| ())
                .unwrap();
            let reply = crate::common::idle_command(
                app,
                HostCommand::Observe(HostObservation::Execution {
                    data_register: 0,
                    word_address: None,
                }),
            );
            let Ok(HostValue::Execution { data_register, .. }) = reply.value else {
                panic!(
                    "{phase}: guest register observation failed: {:?}",
                    reply.value
                );
            };
            let cck = reply.status.cck;
            if cck <= guest_cck_limit && data_register == u32::from(LIBRARY_READBACK_COMPLETE) {
                break;
            }
            let reason = if cck > guest_cck_limit {
                "disk program exceeded two guest seconds"
            } else if !reply.status.running {
                "machine stopped before disk readback finished"
            } else if Instant::now() >= host_deadline {
                "host watchdog expired before disk readback finished"
            } else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            library_dma_timeout(app, phase, reason, cck, data_register);
        }
        crate::common::command(app, HostCommand::Pause)
            .value
            .unwrap();
        crate::common::wait(app, &egui::Context::default(), |app| {
            !app.host.status.running
        });
        assert!(app.host.status.drives[0].inserted, "{phase}: DF0 is empty");
        assert_eq!(
            app.host.status.drives.map(|drive| drive.read_only),
            [read_only, true, true, true],
            "{phase}: confirmed drive protection"
        );
        let sense = crate::common::read_cpu(app).d_long(1);
        assert_eq!(
            sense & 8 != 0,
            !read_only,
            "{phase}: guest sampled CIA-A PA={sense:#04x}"
        );
        let raw = crate::common::read_memory(app, 0x5000, 1082);
        // Paula can synchronize on either of the two consecutive sync words.
        let header = if raw.starts_with(&[0x44, 0x89]) { 2 } else { 0 };
        let decode = |odd: u32, even: u32| (odd & 0x5555_5555) << 1 | (even & 0x5555_5555);
        let longs = |start, end| {
            raw[start..end]
                .chunks_exact(4)
                .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
        };
        let mut info = longs(header, header + 8);
        assert_eq!(
            decode(info.next().unwrap(), info.next().unwrap()),
            0xff00_000b,
            "{phase}: guest DMA did not read sector zero of track zero"
        );
        let offset = header + 56;
        let payload: Vec<u8> = longs(offset, offset + 512)
            .zip(longs(offset + 512, offset + 1024))
            .flat_map(|(odd, even)| decode(odd, even).to_be_bytes())
            .collect();
        assert_library_bytes(&payload, expected, &format!("{phase}: guest sector"));
    }

    #[test]
    fn library_guest_updates_only_the_imported_copy_and_a_fresh_process_reads_it() {
        use gui::library_edit::{GameDraft, StartupDisk};
        if let Some(root) = std::env::var_os(SUBPROCESS_LIBRARY) {
            let root = std::path::PathBuf::from(root);
            let mut app = player_app(&root);
            let game = GameLibrary::discover(&root).unwrap().games.remove(0);
            app.start_library_game(game, None, true);
            crate::common::wait(&mut app, &egui::Context::default(), |app| {
                app.host.status.running
            });
            assert!(app.host.status.drives[0].read_only);
            assert_library_dma_readback(&mut app, "Separate process", true, &LIBRARY_PAYLOAD);
            return;
        }

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let original = vec![0x11; ADF_BYTES];
        let source = root.join("imported.adf");
        fs::write(&source, &original).unwrap();
        fs::write(root.join("kick.rom"), library_recording_rom()).unwrap();
        let mut draft = GameDraft::new("standard".into());
        draft.name = "Writable game".into();
        assert!(draft.add_disks(&[source.clone()]).is_empty());
        draft.select_startup_disk(0, Some(StartupDisk::Pending(draft.imports()[0].key())));
        let game = draft.save(root, [true; 4]).unwrap().game;
        let copy = game
            .directory
            .join("disks")
            .join(&game.manifest.disks[0].filename);
        let mut app = player_app(root);
        app.start_library_game(game, None, true);
        crate::common::wait(&mut app, &egui::Context::default(), |app| {
            app.host.status.running
        });
        assert!(
            app.host.status.drives[0].read_only,
            "Protected first boot: DF0 starts writable"
        );
        assert_library_dma_readback(&mut app, "Protected first boot", true, &original[..512]);
        assert_library_bytes(
            &fs::read(&copy).unwrap(),
            &original,
            "Protected first boot: library ADF",
        );
        assert_library_bytes(
            &fs::read(&source).unwrap(),
            &original,
            "Protected first boot: import source",
        );

        let protection = crate::common::command(&mut app, read_only(0, false));
        protection.value.unwrap();
        assert!(
            protection.status.drives[0].inserted && !protection.status.drives[0].read_only,
            "DF0 did not confirm a writable mount before Reset: {:?}",
            protection.status.drives[0]
        );
        let generation = protection.status.generation;
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 1000.0))
            .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
        click(&mut h, "Reset");
        crate::common::wait_harness(&mut h, |app| {
            app.host.status.generation > generation || app.file_error.is_some()
        });
        assert!(
            h.state().file_error.is_none() && h.state().host.status.running,
            "Writable after Reset: the player did not restart: {:?}",
            h.state().file_error
        );
        assert_library_dma_readback(
            h.state_mut(),
            "Writable after Reset",
            false,
            &LIBRARY_PAYLOAD,
        );
        let mut expected = original.clone();
        expected[..512].copy_from_slice(&LIBRARY_PAYLOAD);
        assert_library_bytes(
            &fs::read(&copy).unwrap(),
            &expected,
            "Writable after Reset: library ADF before eject",
        );
        assert_library_bytes(
            &fs::read(&source).unwrap(),
            &original,
            "Writable after Reset: import source",
        );
        drop(h);

        // Reopen the library in a separate process with its own filesystem
        // reads, host owner and machine. Run this exact case in read-only mode.
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", LIBRARY_WRITE_TEST, "--nocapture"])
            .env(SUBPROCESS_LIBRARY, root)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{stderr}"
        );
        assert_library_bytes(
            &fs::read(copy).unwrap(),
            &expected,
            "Separate process: library ADF",
        );
        assert_library_bytes(
            &fs::read(source).unwrap(),
            &original,
            "Separate process: import source",
        );
    }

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
            saved.state.floppy.drives[0].tracks_match_adf(&original_adf),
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
            restored.floppy.drives[0].tracks_match_adf(&current),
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
        app.player.library_root = Some(root.to_path_buf());
        app.player.library = GameLibrary::discover(root).unwrap();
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
