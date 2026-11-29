//! Three index-relative DMA copies through the native player's actual file bindings.

use super::*;
use config::custom_reg::{agnus, paula};

const TRACKS: usize = 160;
const BITS: usize = 101_312;
const BYTES: usize = BITS / 8;
const WORDS: u16 = (BITS / 16) as u16;
const TABLE_END: usize = 12 + TRACKS * 12;
const SYNC: u16 = 0x5224;
const BUFFER: u16 = 0x4000;
const FAST_CCK: usize = 7;

fn fixture(destination: bool) -> Vec<u8> {
    let mut disk = b"UAE-1ADF".to_vec();
    disk.extend([0, 0, 0, TRACKS as u8]);
    for _ in 0..TRACKS {
        disk.extend([0, 0, 0, 1]);
        disk.extend((BYTES as u32).to_be_bytes());
        disk.extend((BITS as u32).to_be_bytes());
    }
    let legal = [0xaaaau16, 0x9254, 0xaa54, 0x92aa];
    for track in 0..TRACKS {
        disk.extend(SYNC.to_be_bytes());
        // Distinct tracks with a single missing-clock sync at index.
        let mut seed = 31 + (track as u32 + 1) * 293 + u32::from(destination) * 7559;
        for _ in 1..WORDS {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            disk.extend(legal[(seed >> 30) as usize].to_be_bytes());
        }
    }
    disk
}

fn track(disk: &[u8], surface: usize) -> &[u8] {
    let start = TABLE_END + surface * BYTES;
    &disk[start..start + BYTES]
}

fn immediate(program: &mut Vec<u8>, opcode: u16, value: u16, address: u32) {
    program.extend(opcode.to_be_bytes());
    program.extend(value.to_be_bytes());
    program.extend(address.to_be_bytes());
}

fn control(program: &mut Vec<u8>, levels: u8) {
    immediate(program, 0x13fc, u16::from(levels), 0xbfd100);
}

fn custom(program: &mut Vec<u8>, register: u16, value: u16) {
    immediate(program, 0x33fc, value, 0xdff000 + u32::from(register));
}

// Each leg is a short guest program. The host changes PC between legs to inspect
// the Chip RAM result. Only Agnus writes or supplies the transfer buffer.
fn copy_program(surface: usize, steps: usize, write: bool) -> Vec<u8> {
    let mut program = Vec::new();
    let side = if surface % 2 == 0 { 4 } else { 0 };
    let both = 0x61 | side; // Select DF0 and DF1, STEP released, direction inward.
    if !write && steps != 0 {
        control(&mut program, both);
        // MOVE.W #steps-1,D3. Pulse STEP for both drives and wait for head travel.
        program.extend([0x36, 0x3c]);
        program.extend(((steps - 1) as u16).to_be_bytes());
        let loop_start = program.len();
        control(&mut program, both & !1);
        control(&mut program, both);
        program.extend([0x34, 0x3c, 0x10, 0, 0x51, 0xca, 0xff, 0xfe]); // DBRA D2
        program.extend([0x51, 0xcb]); // DBRA D3
        let relative = loop_start as i16 - program.len() as i16;
        program.extend(relative.to_be_bytes());
    }
    control(&mut program, (if write { 0x69 } else { 0x71 }) | side);
    // Wait for READY, then a fresh INDEX. Both spindle motors stay latched.
    program.extend([0x08, 0x39, 0, 5, 0, 0xbf, 0xe0, 1, 0x66, 0xf6]);
    program.extend([0x10, 0x39, 0, 0xbf, 0xdd, 0]);
    program.extend([0x08, 0x39, 0, 4, 0, 0xbf, 0xdd, 0, 0x67, 0xf6]);
    for (reg, value) in [
        (paula::REGISTER_DSKLEN, 0),
        (paula::REGISTER_INTREQ, 0x1002),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, BUFFER),
        (paula::REGISTER_DSKSYNC, SYNC),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
    ] {
        custom(&mut program, reg, value);
    }
    let length = (if write { 0xc000 } else { 0x8000 }) | WORDS;
    custom(&mut program, paula::REGISTER_DSKLEN, length);
    custom(&mut program, paula::REGISTER_DSKLEN, length);
    // Wait for DSKBLK, acknowledge it and record the completed leg in D7.
    program.extend([
        0x34, 0x39, 0, 0xdf, 0xf0, 0x1e, 0x08, 0x02, 0, 1, 0x67, 0xf4,
    ]);
    program.extend([0x52, 0x87, 0x60, 0xfe]); // ADDQ.L #1,D7; BRA.S here
    program
}

fn completed(owner: &mut MachineOwner, count: u32) -> bool {
    let HostValue::Cpu(cpu) = execute(owner, HostCommand::ReadCpu) else {
        panic!("No CPU observation");
    };
    cpu.d_long(7) == count
}

fn finish_leg(owner: &mut MachineOwner, count: u32) {
    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    for _ in 0..110 {
        run_field(owner, &exchange, &mut 0);
        if completed(owner, count) {
            run_field(owner, &exchange, &mut 0); // Let the FIFO finish and the gate reach the head.
            return;
        }
    }
    panic!("The guest did not complete DMA leg {count}");
}

fn guest_buffer(owner: &mut MachineOwner) -> Vec<u8> {
    let mut bytes = Vec::new();
    while bytes.len() < BYTES {
        let length = (BYTES - bytes.len()).min(gui::host_commands::MAX_INSPECTION_BYTES);
        let HostValue::Memory { bytes: part, .. } = execute(
            owner,
            HostCommand::ReadMemory {
                address: u32::from(BUFFER) + bytes.len() as u32,
                length,
            },
        ) else {
            panic!("No Chip RAM buffer");
        };
        bytes.extend(part);
    }
    bytes
}

fn bit(bytes: &[u8], n: usize) -> bool {
    bytes[n / 8] & (0x80 >> (n % 8)) != 0
}

fn set_bit(bytes: &mut [u8], n: usize, value: bool) {
    let mask = 0x80 >> (n % 8);
    if value {
        bytes[n / 8] |= mask;
    } else {
        bytes[n / 8] &= !mask;
    }
}

// Trace the pins from the same pre-write machine state, without a host binding.
// Only INDEX and the gate establish the origin. Every expected data pulse
// comes from the independently generated source stream.
fn write_origin(state: &machine_loop::A500State, stream: &[u8]) -> (usize, usize) {
    let mut probe = DebuggerSession::new();
    probe.load_state(state);
    let m = &mut probe.machine;
    let lap = m.config.video_standard().color_clock_hz() as usize / 5;
    let mut index = None;
    let mut gate = None;
    for elapsed in 0..4 * lap {
        let released = m.floppy.pins.index_high;
        m.step_cck();
        let pins = m.floppy.pins;
        if released && !pins.index_high {
            index = Some(elapsed);
        }
        if !pins.write_enable_high {
            let (start, _) = *gate.get_or_insert_with(|| (elapsed, elapsed - index.unwrap()));
            let delta = elapsed - start;
            assert!(delta < BITS * FAST_CCK);
            let pulse = delta % FAST_CCK == 0 && bit(stream, delta / FAST_CCK);
            assert_eq!(
                !pins.write_data_high, pulse,
                "Guest write pin at CCK {delta}"
            );
        } else if let Some((start, angle)) = gate {
            assert_eq!(elapsed - start, BITS * FAST_CCK);
            return (angle, lap);
        }
    }
    panic!("Guest write gate did not close");
}

fn expected_turn(before: &[u8], stream: &[u8], angle: usize, lap: usize) -> (Vec<u8>, usize) {
    let mut expected = before.to_vec();
    let duration = BITS * FAST_CCK;
    let mut untouched = None;
    for n in 0..BITS {
        let original_pulse_tick = ((n + 1) * lap).div_ceil(BITS) % lap;
        let since_start = (original_pulse_tick + lap - angle) % lap;
        if since_start < duration {
            set_bit(&mut expected, n, false);
        } else if since_start >= duration + 14 && since_start + 14 < lap {
            untouched = Some(n);
        }
    }
    for n in 0..BITS {
        if bit(stream, n) {
            let tick = (angle + n * FAST_CCK) % lap;
            let boundary = (2 * tick * BITS + lap) / (2 * lap);
            set_bit(&mut expected, (boundary + BITS - 1) % BITS, true);
        }
    }
    (expected, untouched.unwrap())
}

#[test]
fn guest_copies_three_extended_surfaces_through_chip_ram_and_resumes_the_open_write() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.adf");
    let destination = directory.path().join("destination.adf");
    let original = fixture(false);
    let initial_target = fixture(true);
    let mut expected = initial_target.clone();
    fs::write(&source, &original).unwrap();
    fs::write(&destination, &expected).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "source", &source));
    execute(&mut owner, file_mount(1, "target", &destination));
    execute(&mut owner, read_only(1, false));
    assert!(owner.status().drives[0].read_only);

    let exchange = VideoExchange::new(vec![0; owner.video_storage_len()]);
    for (i, (surface, steps)) in [(0, 0), (80, 40), (159, 39)].into_iter().enumerate() {
        load_guest_program(&mut owner, copy_program(surface, steps, false));
        finish_leg(&mut owner, i as u32 * 2 + 1);
        let mut stream = track(&original, surface).to_vec();
        stream.rotate_left(2); // WORDSYNC starts DMA immediately after the sync word.
        assert_eq!(
            guest_buffer(&mut owner),
            stream,
            "DF0 surface {surface} read"
        );
        load_guest_program(&mut owner, copy_program(surface, 0, true));
        let before = captured_state(&mut owner);
        let (angle, lap) = write_origin(&before, &stream);
        drop(before);
        let (turn, untouched) = expected_turn(track(&expected, surface), &stream, angle, lap);
        let start = TABLE_END + surface * BYTES;
        if i == 0 {
            // Save after physical writes and with substantial DMA data remaining.
            for field in 0..35 {
                run_field(&mut owner, &exchange, &mut 0);
                let partial = captured_state(&mut owner);
                if !partial.floppy.pins.write_enable_high
                    && (0x4800..0x6000).contains(&partial.agnus.dskpt)
                {
                    execute(&mut owner, HostCommand::QuickSave);
                    break;
                }
                assert!(field < 34, "No mid-track capture");
            }
        }
        finish_leg(&mut owner, i as u32 * 2 + 2);
        expected[start..start + BYTES].copy_from_slice(&turn);
        let check_destination = |expected: &[u8]| {
            let actual = fs::read(&destination).unwrap();
            let difference = actual.iter().zip(expected).position(|(a, b)| a != b);
            assert_eq!(
                difference, None,
                "First difference in DF1 after surface {surface}"
            );
            assert_eq!(actual.len(), expected.len());
        };
        check_destination(&expected);
        if i == 0 {
            let mut edited = initial_target.clone();
            let value = !bit(track(&edited, surface), untouched);
            set_bit(&mut edited[start..start + BYTES], untouched, value);
            fs::write(&destination, &edited).unwrap();
            let load = quick_load(&owner, &[("source", &source), ("target", &destination)]);
            execute(&mut owner, load);
            assert_eq!(
                fs::read(&destination).unwrap(),
                edited,
                "Quick Load wrote to DF1"
            );
            pause(&mut owner);
            finish_leg(&mut owner, 2);
            set_bit(&mut expected[start..start + BYTES], untouched, value);
            check_destination(&expected);
        }
    }
    assert_eq!(fs::read(source).unwrap(), original);
}
