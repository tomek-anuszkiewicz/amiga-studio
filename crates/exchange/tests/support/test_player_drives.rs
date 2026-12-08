#![allow(clippy::unwrap_used, clippy::panic)]

#[cfg(not(target_arch = "wasm32"))]
#[path = "player_drives/extended_copy.rs"]
mod extended_copy;

#[path = "player_drives/native_write_access.rs"]
mod native_write_access;

#[path = "player_drives/unique_mounts.rs"]
mod unique_mounts;

use crate::host_commands::EditRegister;
use crate::host_commands::{
    DiskFile, GameStartup, HostCommand, HostReply, HostRequest, HostValue, RestoreMedia,
    StudioCommand, StudioValue,
};
use crate::host_owner::MachineOwner;
#[cfg(not(target_arch = "wasm32"))]
use crate::host_runtime::{Frontend, Lifecycle, Startup, Wake};
use crate::host_video::VideoExchange;
use crate::machine_config::DeviceKind;
use crate::media::{MachineSetup, StartupDisk};
use crate::save_metadata::SaveAssociation;
use debugger::DebuggerSession;
use physical_memory::{AddressBus, BusResult};
use save_state::disk_image::tracks_match_adf;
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
    while !owner.prepare_disk_command(&command) {
        let settled = settle_delivered(owner);
        if settled == 0 {
            let time = owner.machine.cck as f64
                / f64::from(owner.machine.config.video_standard().color_clock_hz());
            owner.advance(time + 0.02, || 0.0);
        }
    }
    let reply = owner.execute(owner.status().request(1, command));
    settle_delivered(owner);
    reply
}

fn settle_delivered(owner: &mut MachineOwner) -> usize {
    let tracks = owner.take_closed_tracks();
    let count = tracks.len();
    if count > 0 {
        let (send, receive) = async_channel::unbounded();
        let mut service = crate::host_media::DiskWriteService::default();
        for track in tracks {
            let send = send.clone();
            service.submit(track, move |result| {
                send.try_send(result).unwrap();
            });
        }
        for _ in 0..count {
            owner.complete_disk_write(receive.recv_blocking().unwrap());
        }
    }
    count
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
        crate::host_commands::ViewMode::Developer,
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
            read_only: true,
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
            .take(|_| crate::host_video::PictureChoice::Accept, true, || {})
            .unwrap();
        settle_delivered(owner);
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
    for offset in (0..length + 2).step_by(crate::host_commands::MAX_INSPECTION_BYTES) {
        let HostValue::Studio(StudioValue::Memory { bytes: block, .. }) = execute(
            owner,
            HostCommand::Studio(StudioCommand::ReadMemory {
                address: 0x4000 + offset as u32,
                length: (length + 2 - offset).min(crate::host_commands::MAX_INSPECTION_BYTES),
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
    Box::new(owner.machine.save_state())
}

struct DiskRuntime {
    frontend: Frontend,
    lifecycle: Lifecycle,
    status: crate::host_commands::HostStatus,
    request_id: u64,
}

fn start_floppy_log(owner: MachineOwner, data_directory: &Path) -> DiskRuntime {
    let status = owner.status();
    let (frontend, worker) = crate::queues(Wake::new(|_| {}));
    let mut startup = Startup::from_owner(owner);
    startup.floppy_log_directory = Some(Some(data_directory.to_owned()));
    let lifecycle = crate::start(worker, startup).unwrap();
    DiskRuntime {
        frontend,
        lifecycle,
        status,
        request_id: 0,
    }
}

fn runtime_reply(runtime: &mut DiskRuntime, command: HostCommand) -> HostReply {
    use std::time::{Duration, Instant};
    runtime.request_id += 1;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut command = command;
    loop {
        match runtime
            .frontend
            .commands
            .try_send(runtime.status.request(runtime.request_id, command))
        {
            Ok(()) => break,
            Err(busy) => command = busy.0,
        }
        assert!(
            Instant::now() < deadline,
            "Disk command queue remained busy"
        );
        std::thread::yield_now();
    }
    loop {
        while let Some(event) = runtime.frontend.events.try_recv().unwrap() {
            if let crate::host_commands::FrontendEvent::Reply(reply) = event {
                assert_eq!(reply.id, runtime.request_id);
                runtime.status = reply.status;
                return reply;
            }
        }
        assert!(Instant::now() < deadline, "Missing disk command reply");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn finish_floppy_log(mut runtime: DiskRuntime, data_directory: &Path) -> String {
    use std::time::{Duration, Instant};
    runtime_reply(&mut runtime, HostCommand::Shutdown)
        .value
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !runtime.lifecycle.finish_shutdown().unwrap() {
        assert!(Instant::now() < deadline, "Shutdown did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    fs::read_to_string(data_directory.join("floppy-errors.log")).unwrap()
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
        read_only: true,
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
        read_only: [true; 4],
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
fn sector_at_index(surface: u8, data: &[u8; 512], label: u32) -> Vec<u8> {
    const MASK: u32 = 0x5555_5555;
    fn pair(word: u32) -> [u32; 2] {
        [(word >> 1) & MASK, word & MASK]
    }
    let mut header = Vec::new();
    let info = u32::from_be_bytes([0xff, surface, 0, 11]);
    for word in [info, label, 0, 0, 0] {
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

fn indexed_sector_write(
    surface: u8,
    data: &[u8; 512],
    trailing_bytes: usize,
) -> (Vec<u8>, Vec<u8>) {
    use config::custom_reg::{agnus, paula};
    let mut sector = sector_at_index(surface, data, 0x1234_5678);
    sector.resize(sector.len() + trailing_bytes, 0xaa);
    let length = 0xc000 | sector.len() as u16 / 2;
    let head_select = 0x77 & !(surface << 2);
    let mut program = vec![
        0x13,
        0xfc,
        0,
        head_select,
        0x00,
        0xbf,
        0xd1,
        0x00, // Select DF0 and its requested head.
        0x08,
        0x39,
        0x00,
        0x05,
        0x00,
        0xbf,
        0xe0,
        0x01, // Test active-low READY.
        0x66,
        0xf6, // Wait for spin-up.
        0x10,
        0x39,
        0x00,
        0xbf,
        0xdd,
        0x00, // Clear an earlier CIA-B INDEX interrupt.
        0x08,
        0x39,
        0x00,
        0x04,
        0x00,
        0xbf,
        0xdd,
        0x00, // Test pending INDEX.
        0x67,
        0xf6, // Wait for a new index pulse.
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
    write_sector_on_surface(owner, 0, data);
}

fn write_sector_on_surface(owner: &mut MachineOwner, surface: u8, data: &[u8; 512]) {
    let (sector, program) = indexed_sector_write(surface, data, 0);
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
fn mounts_exclude_the_same_file_with_either_protection_setting() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shared.adf");
    let alias = directory.path().join("shared-alias.adf");
    let other_path = directory.path().join("other.adf");
    fs::write(&path, vec![0; ADF_BYTES]).unwrap();
    fs::hard_link(&path, &alias).unwrap();
    fs::write(&other_path, vec![0; ADF_BYTES]).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "first", &path));
    execute(&mut owner, file_mount(2, "same-bytes", &other_path));
    // Pulse STEP on both mounted drives, then select only DF0.
    assert_eq!(guest_disk_status(&mut owner, &[0x46, 0x47, 0x77]), 0x04);
    let original = owner.status().drives;
    let rejected = request(&mut owner, file_mount(1, "alias", &alias));
    assert!(rejected.value.unwrap_err().contains("DF0"));
    assert_eq!(rejected.status.drives, original);
    assert_eq!(guest_disk_status(&mut owner, &[]), 0x04);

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
    let rejected = request(&mut owner, file_mount(2, "second", &path));
    assert!(rejected.value.unwrap_err().contains("DF0"));
    assert!(!rejected.status.drives[2].inserted && rejected.status.drives[2].read_only);
    assert!(!rejected.status.drives[0].read_only && rejected.status.drives[0].write_access);
    mount(&mut owner, 0, None, None);
    execute(&mut owner, file_mount(1, "second", &path));
    assert!(owner.status().drives[1].read_only);
    execute(&mut owner, read_only(1, false));
    assert!(!owner.status().drives[1].read_only);
}

#[cfg(windows)]
fn assert_complete_adf(path: &Path, expected: &[u8]) {
    let actual = fs::read(path).unwrap();
    assert_eq!(actual.len(), expected.len());
    assert_eq!(
        actual.iter().zip(expected).position(|(a, b)| a != b),
        None,
        "First differing ADF byte"
    );
}

#[cfg(windows)]
#[test]
fn failed_atomic_publication_reports_once_and_does_not_replay() {
    use std::os::windows::fs::OpenOptionsExt;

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

    // This reader permits the current writable handle and excludes atomic replacement.
    const FILE_SHARE_READ_WRITE: u32 = 3;
    let blocking = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(&path)
        .unwrap();
    let failed_payload = [0x93; 512];
    write_at_index(&mut owner, &failed_payload);
    let status = owner.status().drives[0];
    assert!(status.write_failed && status.inserted && !status.read_only && status.write_access);
    assert_complete_adf(&path, &original);
    let mounted_after_failure = captured_state(&mut owner);
    assert_eq!(
        tracks_match_adf(&mounted_after_failure.floppy.drives[0], &original),
        Some(false)
    );
    assert_eq!(guest_read_sector_zero(&mut owner, 0), [0x9393_9393; 128]);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    let failure = &reports[0];
    assert_eq!(failure.operation, "Publish disk recording");
    assert_eq!(failure.drive, Some(0));
    assert_eq!(failure.medium.as_deref(), Some("source.adf"));
    assert_eq!(
        failure.outcome,
        crate::host_commands::StorageOutcome::NotPublished
    );
    assert!(!failure.space_exhausted && !failure.cause.is_empty());

    execute(&mut owner, HostCommand::QuickSave);
    let captured = saved_machine(&mut owner);
    assert_eq!(captured.header.read_only, [false, true, true, true]);
    let generation = owner.status().generation;
    for view in [
        crate::host_commands::ViewMode::ScreenOnly,
        crate::host_commands::ViewMode::Developer,
    ] {
        execute(&mut owner, HostCommand::SwitchView(view));
        let current = owner.status();
        assert_eq!(current.generation, generation);
        assert_eq!(current.cck, captured.state.cck);
        assert!(current.has_quicksave);
        assert_complete_adf(&path, &original);
        assert!(owner.take_storage_reports().is_empty());
    }
    drop(blocking);
    let second = [0x31; 512];
    write_sector_on_surface(&mut owner, 1, &second);
    let mut expected = original.clone();
    let sector = 11 * 512;
    expected[sector..sector + 512].copy_from_slice(&second);
    assert_complete_adf(&path, &expected);
    assert!(owner.take_storage_reports().is_empty());

    let load = quick_load(&owner, &[("source", &path)]);
    execute(&mut owner, load);
    assert_eq!(owner.status().generation, generation + 1);
    pause(&mut owner);
    execute(&mut owner, file_mount(0, "replacement", &other));
    assert_complete_adf(&path, &expected);
    assert_complete_adf(&other, &replacement);
    assert!(owner.status().drives[0].read_only);
}

#[test]
fn native_reservation_follows_publication_and_survives_write_protection() {
    let directory = tempfile::tempdir().unwrap();
    let disk = directory.path().join("managed.adf");
    let original = vec![0x11; ADF_BYTES];
    fs::write(&disk, &original).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "disk", &disk));
    assert!(competing_writer(&disk).is_err());
    assert!(owner.status().drives[0].read_only);
    assert_eq!(guest_disk_status(&mut owner, &[0x76, 0x77]), 0x04);
    execute(&mut owner, read_only(0, false));

    let data = [0x72; 512];
    write_at_index(&mut owner, &data);
    let mut expected = original;
    expected[..512].copy_from_slice(&data);
    assert_eq!(fs::read(&disk).unwrap(), expected);
    assert!(owner.status().drives[0].write_access);
    assert!(competing_writer(&disk).is_err());

    execute(&mut owner, read_only(0, true));
    assert!(!owner.status().drives[0].write_access);
    assert!(competing_writer(&disk).is_err());
    execute(&mut owner, read_only(0, false));
    assert!(owner.status().drives[0].write_access);
    let data = [0x93; 512];
    write_at_index(&mut owner, &data);
    expected[..512].copy_from_slice(&data);
    assert_eq!(fs::read(&disk).unwrap(), expected);
    mount(&mut owner, 0, None, None);
    assert!(competing_writer(&disk).is_ok());
    execute(&mut owner, file_mount(0, "disk", &disk));
    assert!(competing_writer(&disk).is_err());
    execute(&mut owner, HostCommand::Shutdown);
    assert!(competing_writer(&disk).is_ok());
}

fn competing_writer(path: &Path) -> std::io::Result<fs::File> {
    let file = fs::OpenOptions::new().write(true).open(path)?;
    #[cfg(unix)]
    file.try_lock().map_err(std::io::Error::other)?;
    Ok(file)
}

#[test]
fn refused_replacement_ejects_the_drive_and_refused_startup_releases_only_candidates() {
    let directory = tempfile::tempdir().unwrap();
    let paths =
        ["mounted.adf", "early.adf", "contended.adf"].map(|name| directory.path().join(name));
    for (path, fill) in paths.iter().zip([0x12, 0x34, 0x56]) {
        fs::write(path, vec![fill; ADF_BYTES]).unwrap();
    }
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
        },
    );
    let writable_mount = |drive, id: &str, path: &Path| HostCommand::MountDisk {
        drive,
        disk_id: Some(id.into()),
        name: Some(id.into()),
        file: Some(DiskFile::Native(path.to_owned())),
        bytes: None,
        read_only: false,
    };
    let contended = competing_writer(&paths[2]).unwrap();
    execute(&mut owner, writable_mount(0, "mounted", &paths[0]));
    let refused = request(&mut owner, writable_mount(0, "contended", &paths[2]));
    assert!(refused.value.unwrap_err().contains("DF0"));
    assert!(!refused.status.drives[0].inserted);
    assert!(refused.status.drives[0].read_only);
    assert!(!refused.status.drives[0].write_access);
    assert!(saved_machine(&mut owner).header.association.mounted[0].is_none());
    assert!(competing_writer(&paths[0]).is_ok());

    execute(&mut owner, writable_mount(0, "mounted", &paths[0]));
    let make_startup = || {
        let HostCommand::ResetPlayer(Some(mut startup)) = game_reset([
            Some(("early", paths[1].as_path())),
            None,
            Some(("contended", paths[2].as_path())),
            None,
        ]) else {
            panic!("Missing startup disks")
        };
        startup.read_only = [false, true, false, true];
        HostCommand::ResetPlayer(Some(startup))
    };
    let previous = owner.status();
    let snapshot = captured_state(&mut owner);
    let refused = request(&mut owner, make_startup());
    let error = refused.value.unwrap_err();
    assert!(
        error.contains("contended") && error.contains("DF2"),
        "{error}"
    );
    assert_eq!(refused.status.generation, previous.generation);
    assert_eq!(refused.status.drives, previous.drives);
    assert_eq!(refused.status.running, previous.running);
    assert_eq!(captured_state(&mut owner), snapshot);
    assert!(competing_writer(&paths[0]).is_err());
    assert!(competing_writer(&paths[1]).is_ok());

    drop(contended);
    let reset = request(&mut owner, make_startup());
    let HostValue::PlayerReset(mounted) = reset.value.unwrap() else {
        panic!("Missing reset drive IDs")
    };
    assert_eq!(
        mounted,
        [Some("early".into()), None, Some("contended".into()), None]
    );
    assert!(reset.status.running);
    assert_eq!(
        reset.status.drives.map(|drive| drive.write_access),
        [true, false, true, false]
    );
    assert_eq!(fs::read(&paths[0]).unwrap(), vec![0x12; ADF_BYTES]);
    assert_eq!(fs::read(&paths[1]).unwrap(), vec![0x34; ADF_BYTES]);
    assert_eq!(fs::read(&paths[2]).unwrap(), vec![0x56; ADF_BYTES]);
}

#[test]
fn manual_disk_selection_restores_saved_sources_after_swapping_live_drives() {
    let mut owner = owner_with_latched_motors();
    mount(&mut owner, 0, Some("a"), Some(0x11));
    mount(&mut owner, 1, Some("b"), Some(0x22));
    execute(&mut owner, HostCommand::QuickSave);
    mount(&mut owner, 0, Some("b"), Some(0x22));
    mount(&mut owner, 1, Some("a"), Some(0x11));
    let load = quick_load(&owner, &[]);
    execute(&mut owner, load);
    assert_eq!(
        owner
            .sources
            .disks
            .each_ref()
            .map(|source| source.as_ref().map(|image| image.bytes.as_slice())),
        [
            Some(vec![0x11; ADF_BYTES].as_slice()),
            Some(vec![0x22; ADF_BYTES].as_slice()),
            None,
            None
        ]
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
                crate::media::SourceImage {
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
        config: crate::machine_config::MachineConfig::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true; 4],
        rom: sources.rom.as_ref().unwrap().bytes.clone(),
        disks: sources
            .disks
            .each_ref()
            .map(|disk| disk.as_ref().map(|image| image.bytes.clone())),
    };
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::host_commands::ViewMode::Developer,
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
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::host_commands::ViewMode::Developer,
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
            register: crate::host_commands::EditRegister::D(7),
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
                media: crate::host_commands::RestoreMedia::default(),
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
    let mut owner = MachineOwner::from_debugger(
        *Box::new(DebuggerSession::new()),
        crate::host_commands::ViewMode::Developer,
    );
    execute(
        &mut owner,
        HostCommand::RestorePlayer {
            media: crate::host_commands::RestoreMedia::default(),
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
