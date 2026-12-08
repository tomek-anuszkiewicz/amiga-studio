use crate::common;
use config::custom_reg::{agnus, paula};
use gui::host_commands::{
    HostCommand, HostObservation, HostValue, StudioCommand, MAX_INSPECTION_BYTES,
};
use gui::{EditRegister, EmulatorApp};
use std::time::{Duration, Instant};

const PROGRAM_ADDRESS: u32 = 0xc0_1000;
pub const BUFFER_ADDRESS: u16 = 0x4000;
// A revolution plus another sector includes every sector at any starting angle.
const SECTOR_SEARCH_WORDS: u16 = 6800;
// Paula can drop the last requested word when its read FIFO is empty.
const WORD_COUNT: u16 = SECTOR_SEARCH_WORDS + 1;
const GUARDED_WORD_COUNT: u16 = WORD_COUNT + 2;
// A word of sixteen consecutive one bits cannot come from the formatted MFM track.
const BUFFER_MARKER: u16 = 0xffff;
const BUFFER_START: u32 = BUFFER_ADDRESS as u32 - 2;

fn prepare_sector_read(app: &mut EmulatorApp, drive: usize, tail: &[u8]) -> u32 {
    fn immediate(program: &mut Vec<u8>, opcode: u16, value: u16, address: u32) {
        program.extend(opcode.to_be_bytes());
        program.extend(value.to_be_bytes());
        program.extend(address.to_be_bytes());
    }

    assert!(!app.host.status.running);
    let select = 0x7f & !(1 << (drive + 3));
    let mut program = vec![0x46, 0xfc, 0x27, 0x00]; // Mask interrupts while polling.
    for (address, value) in [
        (0xbfe001, 0xfe),
        (0xbfe201, 1), // Release the ROM overlay over Chip RAM.
        (0xbfd100, 0xff),
        (0xbfd300, 0xff), // Make CIA-B drive controls outputs.
        (0xbfd100, 0x7f),
        (0xbfd100, select), // Latch the motor on the selected drive's lower head.
    ] {
        immediate(&mut program, 0x13fc, value, address);
    }
    // BTST #5,CIA-A PRA and BNE.S back to BTST until READY is active low.
    program.extend([0x08, 0x39, 0, 5, 0, 0xbf, 0xe0, 1, 0x66, 0xf6]);
    immediate(
        &mut program,
        0x33fc,
        0,
        0xdff000 + u32::from(paula::REGISTER_DSKLEN),
    );
    // The overlay is off and DMA is stopped. Fill the destination and its guards.
    program.extend([0x20, 0x7c]); // MOVEA.L #BUFFER_START,A0
    program.extend(BUFFER_START.to_be_bytes());
    program.extend([0x30, 0x3c]); // MOVE.W #count-1,D0
    program.extend((GUARDED_WORD_COUNT - 1).to_be_bytes());
    program.extend([0x30, 0xfc]); // MOVE.W #marker,(A0)+
    program.extend(BUFFER_MARKER.to_be_bytes());
    program.extend([0x51, 0xc8, 0xff, 0xfa]); // DBF D0 back to MOVE.W
    for (address, value) in [
        (paula::REGISTER_INTREQ, 0x1002),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, BUFFER_ADDRESS),
        (paula::REGISTER_DSKSYNC, 0x4489),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_DSKLEN, 0x8000 | WORD_COUNT),
        (paula::REGISTER_DSKLEN, 0x8000 | WORD_COUNT),
    ] {
        immediate(&mut program, 0x33fc, value, 0xdff000 + u32::from(address));
    }
    let tail_address = PROGRAM_ADDRESS + program.len() as u32;
    program.extend(tail);
    common::edit_fixture(
        app,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: PROGRAM_ADDRESS,
            bytes: program,
            restart_instruction: false,
        }),
    );
    common::edit_fixture(
        app,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::PC,
            value: PROGRAM_ADDRESS,
        }),
    );
    tail_address
}

/// Start a fresh guest DMA read on the installed drive, then decode one sector of track zero.
pub fn read_sector(app: &mut EmulatorApp, drive: usize, sector: u8) -> [u8; 512] {
    read_sector_with_timeout(app, drive, sector, Duration::from_secs(10))
}

pub fn read_sector_with_timeout(
    app: &mut EmulatorApp,
    drive: usize,
    sector: u8,
    timeout: Duration,
) -> [u8; 512] {
    const COMPLETION_REGISTER: u8 = 7;
    const DMA_COMPLETE: u8 = 1;
    // MOVE.W INTREQR,D2; BTST #1,D2; BEQ.S back to MOVE until DSKBLK is set.
    let mut wait_for_completion = vec![
        0x34, 0x39, 0, 0xdf, 0xf0, 0x1e, 0x08, 0x02, 0, 1, 0x67, 0xf4,
    ];
    // MOVEQ #1,D7 after DSKBLK, then BRA.S to itself.
    wait_for_completion.extend([0x70 | (COMPLETION_REGISTER << 1), DMA_COMPLETE, 0x60, 0xfe]);
    prepare_sector_read(app, drive, &wait_for_completion);
    let completion_register = usize::from(COMPLETION_REGISTER);
    common::edit_fixture(
        app,
        HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::D(completion_register),
            value: 0,
        }),
    )
    .value
    .unwrap();
    let run = common::command(app, HostCommand::Run);
    run.value.unwrap();
    let start_cck = run.status.cck;
    let deadline = Instant::now() + timeout;
    loop {
        let reply = common::idle_command(
            app,
            HostCommand::Observe(HostObservation::Execution {
                data_register: completion_register,
                word_address: None,
            }),
        );
        let HostValue::Execution { data_register, .. } = reply.value.unwrap() else {
            panic!("Missing guest DMA completion register");
        };
        if data_register == u32::from(DMA_COMPLETE) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Guest DMA on DF{drive} timed out with D{COMPLETION_REGISTER} = {data_register:#010x} (CCK {start_cck} to {})",
            reply.status.cck
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    common::command(app, HostCommand::Pause).value.unwrap();
    common::wait(app, &egui::Context::default(), |app| {
        !app.host.status.running
    });
    let observed = common::snapshot(app);
    let buffer_length = usize::from(GUARDED_WORD_COUNT) * 2;
    let mut bytes = Vec::with_capacity(buffer_length);
    for offset in (0..buffer_length).step_by(MAX_INSPECTION_BYTES) {
        bytes.extend(common::read_memory(
            app,
            BUFFER_START + offset as u32,
            (buffer_length - offset).min(MAX_INSPECTION_BYTES),
        ));
    }
    let words: Vec<_> = bytes
        .chunks_exact(2)
        .map(|word| u16::from_be_bytes(word.try_into().unwrap()))
        .collect();
    let [before, search_words @ .., terminal, after] = words.as_slice() else {
        panic!("Incomplete guest DMA buffer");
    };
    assert_eq!(*before, BUFFER_MARKER, "DMA wrote before its buffer");
    assert_eq!(*after, BUFFER_MARKER, "DMA wrote past its requested length");
    assert!(
        !search_words.contains(&BUFFER_MARKER),
        "DMA left part of the sector search window unwritten"
    );
    let written_words = u32::from(SECTOR_SEARCH_WORDS) + u32::from(*terminal != BUFFER_MARKER);
    assert_eq!(
        observed.agnus.dskpt,
        u32::from(BUFFER_ADDRESS) + written_words * 2
    );
    let long = |pair: &[u16]| u32::from(pair[0]) << 16 | u32::from(pair[1]);
    let combine = |odd: u32, even: u32| (odd & 0x5555_5555) << 1 | (even & 0x5555_5555);
    let header = u32::from_be_bytes([0xff, 0, sector, 11 - sector]);
    let frame = search_words
        .windows(541)
        .find(|frame| {
            frame[0] == 0x4489 && combine(long(&frame[1..3]), long(&frame[3..5])) == header
        })
        .unwrap_or_else(|| {
            panic!("Guest data on DF{drive} did not include track zero sector {sector}")
        });
    let mut payload = [0; 512];
    for (index, destination) in payload.chunks_exact_mut(4).enumerate() {
        let odd = 29 + index * 2;
        let even = odd + 256;
        destination
            .copy_from_slice(&combine(long(&frame[odd..]), long(&frame[even..])).to_be_bytes());
    }
    payload
}

/// Stop in Studio once the first word reaches Chip RAM and the read is still active.
pub fn pause_during_sector_read(app: &mut EmulatorApp, drive: usize) {
    // CMPI.W #marker,buffer.W; BEQ.S back to CMPI; BRA.S to itself.
    let [marker_hi, marker_lo] = BUFFER_MARKER.to_be_bytes();
    let [buffer_hi, buffer_lo] = BUFFER_ADDRESS.to_be_bytes();
    let wait_for_data = [
        0x0c, 0x78, marker_hi, marker_lo, buffer_hi, buffer_lo, 0x67, 0xf8,
    ];
    let mut tail = wait_for_data.to_vec();
    tail.extend([0x60, 0xfe]);
    let breakpoint = prepare_sector_read(app, drive, &tail) + wait_for_data.len() as u32;
    let mut breakpoints = debugger::BreakpointManager::new();
    breakpoints.add_pc_breakpoint(breakpoint);
    common::command(
        app,
        HostCommand::Studio(StudioCommand::SetBreakpoints(breakpoints)),
    )
    .value
    .unwrap();
    let run = common::command(app, HostCommand::Run);
    run.value.unwrap();
    common::wait(app, &egui::Context::default(), |app| {
        !app.host.status.running && app.host.status.cck > run.status.cck
    });
    assert_eq!(common::read_cpu(app).instruction_pc(), breakpoint);
    common::command(app, HostCommand::Pause).value.unwrap();
    common::command(
        app,
        HostCommand::Studio(StudioCommand::SetBreakpoints(
            debugger::BreakpointManager::default(),
        )),
    )
    .value
    .unwrap();
}
