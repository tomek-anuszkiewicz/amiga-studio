//! Raw disk transfers through the player's disk bindings and the motherboard.

#[path = "../../../../save_state/tests/support/recording.rs"]
mod recording;

use super::*;
use config::custom_reg::{agnus, paula};
use recording::RecordingFormat;
use save_state::disk_image::prepare_adf;
use std::time::{Duration, Instant};

const TRACKS: usize = 160;
const BITS: usize = 101_312;
const BYTES: usize = BITS / 8;
const WORDS: u16 = (BITS / 16) as u16;
const TABLE_END: usize = 12 + TRACKS * 12;
const SYNC_WORD: usize = 64;
const SYNC: u16 = 0x5224;
const BUFFER: u16 = 0x4000;
const FAST_CCK: usize = 7;
const TURN_CCK: usize = config::VideoStandard::Pal.color_clock_hz() as usize / 5;

fn extended_adf(surfaces: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut disk = b"UAE-1ADF".to_vec();
    disk.extend([0, 0, 0, TRACKS as u8]);
    for surface in 0..TRACKS {
        let populated = surfaces.iter().any(|(index, _)| *index == surface);
        disk.extend([0, 0, 0, 1]);
        let allocation = if populated { BYTES } else { 0 };
        let bits = if populated { BITS } else { 0 };
        disk.extend((allocation as u32).to_be_bytes());
        disk.extend((bits as u32).to_be_bytes());
    }
    for (surface, (index, bytes)) in surfaces.iter().enumerate() {
        assert_eq!(bytes.len(), BYTES, "DF image surface {index}");
        assert!(surface == 0 || surfaces[surface - 1].0 < *index);
        disk.extend(bytes);
    }
    disk
}

fn source_track(seed: u32) -> Vec<u8> {
    let legal = [0xaaaau16, 0x9254, 0xaa54, 0x92aa];
    let mut seed = seed;
    (0..usize::from(WORDS))
        .flat_map(|word| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let value = match word {
                SYNC_WORD => SYNC,
                word if word == SYNC_WORD + 1 => 0x4aaa,
                _ => legal[(seed >> 30) as usize],
            };
            value.to_be_bytes()
        })
        .collect()
}

fn bit(bytes: &[u8], index: usize) -> bool {
    bytes[index / 8] & (0x80 >> (index % 8)) != 0
}

fn set_bit(bytes: &mut [u8], index: usize, value: bool) {
    let mask = 0x80 >> (index % 8);
    if value {
        bytes[index / 8] |= mask;
    } else {
        bytes[index / 8] &= !mask;
    }
}

fn raw_bit_nearest(tick: usize) -> usize {
    // Raw Extended ADF bits describe the trailing boundaries evenly spaced
    // around one turn. At INDEX the nearest trailing boundary is the last bit.
    let boundary = (tick * BITS + TURN_CCK / 2) / TURN_CCK;
    (boundary + BITS - 1) % BITS
}

fn expected_recording(before: &[u8], payload: &[u8], origin: usize) -> Vec<u8> {
    let mut expected = before.to_vec();
    let duration = payload.len() * 8 * FAST_CCK;
    for index in 0..BITS {
        let old_tick = ((index + 1) * TURN_CCK).div_ceil(BITS) % TURN_CCK;
        let since_open = (old_tick + TURN_CCK - origin) % TURN_CCK;
        if since_open < duration {
            set_bit(&mut expected, index, false);
        }
    }
    for index in 0..payload.len() * 8 {
        if bit(payload, index) {
            let tick = (origin + index * FAST_CCK) % TURN_CCK;
            set_bit(&mut expected, raw_bit_nearest(tick), true);
        }
    }
    expected
}

fn ready_session(connections: [bool; 4], cylinder: u8) -> Box<DebuggerSession> {
    let mut session = session_with_latched_motors(connections);
    cia_write(&mut session, 0xbfd100, 0x7f);
    session.machine.step_cycles(3);
    let empty = extended_adf(&[]);
    let clock = session.machine.cck;
    let floppy = &mut session.machine.floppy;
    // The motor latches remain on after deselection. Blank media in a
    // deselected drive permits advancing its clock without connector events.
    assert!(floppy.drives().iter().all(|unit| !unit.selected));
    for (drive, connected) in connections.into_iter().enumerate() {
        if connected {
            let mut unit = floppy.drive_mut(drive);
            unit.insert_disk(prepare_adf(&empty).unwrap());
            unit.cylinder = cylinder;
        }
    }
    let hz = u64::from(config::VideoStandard::Pal.color_clock_hz());
    let at_speed = clock + 1 + hz.div_ceil(2);
    floppy.step_at(clock + 1); // Deliver the mount changes before skipping idle time.
    floppy.step_at(at_speed);
    assert_eq!(floppy.drives().map(|unit| unit.is_ready()), connections);
    // Observe the saved angular position without copying the mounted tracks.
    let angular_tick = |drive| {
        let position = serde_json::to_value(floppy.drive(drive).with_tracks(())).unwrap();
        (position["rotation_bit"].as_u64().unwrap() * hz + position["cell_phase"].as_u64().unwrap())
            / 500_000
    };
    let until_index = TURN_CCK as u64 - angular_tick(0);
    floppy.step_at(at_speed + until_index);
    for (drive, connected) in connections.into_iter().enumerate() {
        if connected {
            let position = serde_json::to_value(floppy.drive(drive).with_tracks(())).unwrap();
            assert_eq!(position["rotation_bit"], 0);
            assert_eq!(position["cell_phase"], 0);
        }
    }
    floppy.rebase_cck(clock);
    session
}

fn move_immediate(program: &mut Vec<u8>, opcode: u16, value: u16, address: u32) {
    program.extend(opcode.to_be_bytes());
    program.extend(value.to_be_bytes());
    program.extend(address.to_be_bytes());
}

fn select_level(drive: usize, surface: usize) -> u8 {
    let side = if surface % 2 == 0 { 4 } else { 0 };
    (0x7b | side) & !(1 << (drive + 3))
}

fn select(owner: &mut MachineOwner, drive: usize, surface: usize) {
    let level = select_level(drive, surface);
    let mut program = Vec::new();
    move_immediate(&mut program, 0x13fc, u16::from(level), 0xbfd100);
    program.extend([0x60, 0xfe]);
    load_guest_program(owner, program);
    for _ in 0..100 {
        let reply = request(owner, HostCommand::Studio(StudioCommand::StepCck));
        reply.value.unwrap();
        let state = captured_state(owner);
        if state.floppy.drives.each_ref().map(|unit| unit.selected)
            == std::array::from_fn(|unit| unit == drive)
            && usize::from(state.floppy.drives[drive].side) == surface % 2
        {
            return;
        }
    }
    panic!("DF{drive} was not selected");
}

fn dma_program(length: u16) -> Vec<u8> {
    let mut program = Vec::new();
    for (reg, value) in [
        (paula::REGISTER_DSKLEN, 0),
        (paula::REGISTER_INTREQ, 0x1002),
        (agnus::REGISTER_DSKPTH, 0),
        (agnus::REGISTER_DSKPTL, BUFFER),
        (paula::REGISTER_DSKSYNC, SYNC),
        (paula::REGISTER_ADKCON, 0x8500),
        (agnus::REGISTER_DMACON, 0x8210),
        (paula::REGISTER_DSKLEN, length),
        (paula::REGISTER_DSKLEN, length),
    ] {
        move_immediate(&mut program, 0x33fc, value, 0xdff000 + u32::from(reg));
    }
    // Wait for DSKBLK, then count the completed operation in D7.
    program.extend([
        0x34, 0x39, 0, 0xdf, 0xf0, 0x1e, 0x08, 0x02, 0, 1, 0x67, 0xf4,
    ]);
    program.extend([0x52, 0x87, 0x60, 0xfe]);
    program
}

fn start_write(owner: &mut MachineOwner, drive: usize, words: u16, index_cck: u64) -> usize {
    load_guest_program(owner, dma_program(0xc000 | words));
    for _ in 0..1000 {
        let reply = request(owner, HostCommand::Studio(StudioCommand::StepCck));
        reply.value.unwrap();
        let state = captured_state(owner);
        if !state.floppy.pins.write_enable_high {
            assert!(state.floppy.drives[drive].selected);
            return (state.cck - index_cck) as usize % TURN_CCK;
        }
    }
    panic!("DF{drive} write did not reach the connector");
}

fn finish_transfer(owner: &mut MachineOwner, count: u32, write_words: Option<u16>) {
    let exchange = MachineOwner::new_video_exchange();
    let mut tick = 0;
    for _ in 0..=14 {
        let HostValue::Studio(StudioValue::Cpu(cpu)) =
            execute(owner, HostCommand::Studio(StudioCommand::ReadCpu))
        else {
            panic!("Missing guest CPU state");
        };
        if cpu.d_long(7) == count {
            if let Some(words) = write_words {
                // DSKBLK can precede the end of the FIFO and gate delivery.
                run_field(owner, &exchange, &mut tick);
                let state = captured_state(owner);
                assert!(state.floppy.pins.write_enable_high);
                assert_eq!(state.agnus.dskpt, u32::from(BUFFER) + 2 * u32::from(words));
            }
            return;
        }
        run_field(owner, &exchange, &mut tick);
    }
    panic!("Guest transfer {count} did not complete");
}

fn assert_image(actual: &[u8], expected: &[u8]) {
    assert_eq!(actual.len(), expected.len());
    let difference = actual.iter().zip(expected).position(|(a, b)| a != b);
    assert_eq!(difference, None, "First differing ADF byte");
}

#[test]
#[cfg(unix)]
fn permission_refresh_keeps_the_mounted_image_format_for_writes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("target.adf");
    let mut ordinary = vec![0x11; ADF_BYTES];
    fs::write(&path, &ordinary).unwrap();
    let mut owner = owner_with_latched_motors();
    execute(&mut owner, file_mount(0, "target", &path));

    // Rewrite the same file without remounting its magnetic tracks.
    let extended = extended_adf(&[(0, vec![0x5a; BYTES])]);
    fs::write(&path, &extended).unwrap();
    execute(&mut owner, read_only(0, false));
    assert!(!owner.status().drives[0].read_only);
    let payload = [0x93; 512];
    write_at_index(&mut owner, &payload);
    assert!(owner.status().drives[0].write_failed);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0]
        .cause
        .contains("The bound disk image format changed during recording"));
    assert_image(&fs::read(&path).unwrap(), &extended);

    execute(&mut owner, read_only(0, true));
    ordinary[512..1024].fill(0x33);
    fs::write(&path, &ordinary).unwrap();
    execute(&mut owner, read_only(0, false));
    assert_image(&fs::read(&path).unwrap(), &ordinary);
    let later = [0xb4; 512];
    write_at_index(&mut owner, &later);
    ordinary[..512].copy_from_slice(&later);
    assert_image(&fs::read(&path).unwrap(), &ordinary);
    assert!(owner.take_storage_reports().is_empty());
}

#[test]
#[cfg(unix)]
fn raw_track_length_change_rejects_the_recording_without_replay() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("target.adf");
    let mut original = extended_adf(&[(0, vec![0x5a; BYTES])]);
    fs::write(&path, &original).unwrap();
    let session = ready_session([true, false, false, false], 0);
    let index_cck = session.machine.cck;
    let mut owner =
        MachineOwner::from_debugger(*session, crate::host_commands::ViewMode::Developer);
    execute(&mut owner, file_mount(0, "target", &path));

    let mut changed_grid = original.clone();
    changed_grid[20..24].copy_from_slice(&((BITS - 8) as u32).to_be_bytes());
    fs::write(&path, &changed_grid).unwrap();
    execute(&mut owner, read_only(0, false));
    select(&mut owner, 0, 0);
    let payload = [0x24, 0x52, 0xa4, 0x4a, 0x92, 0x28, 0x40, 0x14];
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: u32::from(BUFFER),
            bytes: payload.to_vec(),
            restart_instruction: false,
        }),
    );
    start_write(&mut owner, 0, 4, index_cck);
    finish_transfer(&mut owner, 1, Some(4));
    assert!(owner.status().drives[0].write_failed);
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0]
        .cause
        .contains("The current UAE-1ADF raw track length changed during recording"));
    assert_image(&fs::read(&path).unwrap(), &changed_grid);

    execute(&mut owner, read_only(0, true));
    original[TABLE_END + BYTES / 2] ^= 0x81;
    fs::write(&path, &original).unwrap();
    execute(&mut owner, read_only(0, false));
    assert_image(&fs::read(&path).unwrap(), &original);
    assert!(owner.take_storage_reports().is_empty());
}

#[cfg(windows)]
#[test]
fn protected_mount_blocks_external_adf_format_and_track_length_changes() {
    let ordinary = vec![0x11; ADF_BYTES];
    let extended = extended_adf(&[(0, vec![0x5a; BYTES])]);
    let mut changed_grid = extended.clone();
    changed_grid[20..24].copy_from_slice(&((BITS - 8) as u32).to_be_bytes());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("target.adf");
    let mut owner = owner_with_latched_motors();
    for (original, attempted) in [(&ordinary, &extended), (&extended, &changed_grid)] {
        fs::write(&path, original).unwrap();
        execute(&mut owner, file_mount(0, "target", &path));
        assert!(fs::write(&path, attempted).is_err());
        assert_image(&fs::read(&path).unwrap(), original);

        execute(&mut owner, read_only(0, false));
        assert!(owner.status().drives[0].write_access);
        execute(&mut owner, read_only(0, true));
        assert!(fs::write(&path, attempted).is_err());
        assert_image(&fs::read(&path).unwrap(), original);
        assert_eq!(
            tracks_match_adf(&captured_state(&mut owner).floppy.drives[0], original),
            Some(true)
        );
        mount(&mut owner, 0, None, None);
        fs::write(&path, attempted).unwrap();
        assert_image(&fs::read(&path).unwrap(), attempted);
    }
}

#[test]
fn extended_adf_logs_raw_bit_collision_and_preserves_both_mounted_pulses() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collision.adf");
    let data_directory = directory.path().join("app-data");
    let mut coarse_track = vec![0; BYTES];
    coarse_track[0] = 0x80;
    let blank = vec![0; BYTES];
    let mut original = extended_adf(&[(0, coarse_track), (1, blank.clone())]);
    // The first track has 16 bits and a larger, padded allocation. Its only
    // original pulse is one sixteenth of a turn after INDEX.
    original[20..24].copy_from_slice(&16u32.to_be_bytes());
    fs::write(&path, &original).unwrap();

    let session = ready_session([true, false, false, false], 0);
    let index_cck = session.machine.cck;
    let mut owner =
        MachineOwner::from_debugger(*session, crate::host_commands::ViewMode::Developer);
    execute(&mut owner, file_mount(0, "collision", &path));
    execute(&mut owner, read_only(0, false));
    select(&mut owner, 0, 0);

    let record = |owner: &mut MachineOwner, payload: &[u8], count| {
        assert_eq!(payload.len() % 2, 0);
        execute(
            owner,
            HostCommand::Studio(StudioCommand::WriteMemory {
                address: u32::from(BUFFER),
                bytes: payload.to_vec(),
                restart_instruction: false,
            }),
        );
        let words = (payload.len() / 2) as u16;
        let origin = start_write(owner, 0, words, index_cck);
        finish_transfer(owner, count, Some(words));
        origin
    };

    // The guest writes two pulses in adjacent FAST cells. Each lies between
    // INDEX and the halfway point to the next boundary on the file grid.
    let first = record(&mut owner, &[0xc0, 0], 1);
    let second = first + FAST_CCK;
    assert!(first > 0 && second < TURN_CCK / 32);
    let status = owner.status();
    assert!(!status.running && !status.storage_exhausted);
    let drive = status.drives[0];
    assert!(drive.inserted && drive.write_access && !drive.read_only && drive.write_failed);
    let state = captured_state(&mut owner);
    let live_track = &state.floppy.drives[0].tracks().as_ref().unwrap()[0];
    let clock = config::VideoStandard::Pal.color_clock_hz();
    let pulses: Vec<_> = (0..(16 * FAST_CCK))
        .map(|offset| first + offset)
        .filter(|&tick| live_track.pulse_at(tick as u32, clock))
        .collect();
    assert_eq!(pulses, [first, second]);
    assert_image(&fs::read(&path).unwrap(), &original);

    select(&mut owner, 0, 1);
    record(&mut owner, &[0, 0], 2);
    assert_image(&fs::read(&path).unwrap(), &original);
    let payload = [0x24, 0x52, 0xa4, 0x4a, 0x92, 0x28, 0x40, 0x14];
    let origin = record(&mut owner, &payload, 3);
    let projected = expected_recording(&blank, &payload, origin);
    assert_ne!(projected, blank);
    let mut expected = original.clone();
    expected[TABLE_END + BYTES..].copy_from_slice(&projected);
    assert_image(&fs::read(&path).unwrap(), &expected);
    let state = captured_state(&mut owner);
    let retained_track = &state.floppy.drives[0].tracks().as_ref().unwrap()[0];
    assert_eq!(retained_track, live_track);

    let runtime = start_floppy_log(owner, &data_directory);
    let log = finish_floppy_log(runtime, &data_directory);
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["Write disk recording | DF0 | collision.adf | UAE-1ADF track 0, bit 15: two magnetic transitions cannot fit in one raw bit | The update did not reach storage."]
    );
    assert_image(&fs::read(&path).unwrap(), &expected);
}

#[test]
fn manual_quick_load_finishes_a_short_extended_adf_write() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("target.adf");
    let original = extended_adf(&[(0, vec![0x5a; BYTES])]);
    fs::write(&path, &original).unwrap();
    let session = ready_session([true, false, false, false], 0);
    let index_cck = session.machine.cck;
    let mut owner =
        MachineOwner::from_debugger(*session, crate::host_commands::ViewMode::Developer);
    execute(&mut owner, file_mount(0, "target", &path));
    execute(&mut owner, read_only(0, false));
    select(&mut owner, 0, 0);

    let symbols = [0x24, 0x52, 0xa4, 0x4a, 0x92, 0x28, 0x40, 0x14];
    let mut payload: Vec<u8> = (0..512)
        .map(|i| symbols[(i + i / 13) % symbols.len()])
        .collect();
    payload[511] = 0x20;
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: u32::from(BUFFER),
            bytes: payload.clone(),
            restart_instruction: false,
        }),
    );
    let origin = start_write(&mut owner, 0, 256, index_cck);
    for _ in 0..1_024 {
        execute(&mut owner, HostCommand::Studio(StudioCommand::StepCck));
    }
    let partial = captured_state(&mut owner);
    assert!(!partial.floppy.pins.write_enable_high && partial.paula.dma_active);
    assert!((u32::from(BUFFER) + 4..u32::from(BUFFER) + 512).contains(&partial.agnus.dskpt));
    assert_eq!(
        tracks_match_adf(&partial.floppy.drives[0], &original),
        Some(false)
    );
    execute(&mut owner, HostCommand::QuickSave);

    finish_transfer(&mut owner, 1, Some(256));
    let mut current = original;
    // Change bytes just outside the gate's span on the current source. Leave
    // the whole recorded span in its original state, including the suffix.
    let before = raw_bit_nearest((origin + TURN_CCK - 16) % TURN_CCK);
    let after = raw_bit_nearest((origin + payload.len() * 8 * FAST_CCK + 16) % TURN_CCK);
    for outside in [before, after] {
        let value = bit(&current[TABLE_END..], outside);
        set_bit(&mut current[TABLE_END..], outside, !value);
    }
    execute(&mut owner, read_only(0, true));
    let updated = directory.path().join("updated.adf");
    fs::write(&updated, &current).unwrap();
    fs::rename(updated, &path).unwrap();
    let expected_track = expected_recording(&current[TABLE_END..], &payload, origin);
    let mut expected = current.clone();
    expected[TABLE_END..].copy_from_slice(&expected_track);
    let midpoint = raw_bit_nearest((partial.cck - index_cck) as usize) / 8;
    assert_ne!(
        expected[TABLE_END..TABLE_END + midpoint],
        current[TABLE_END..TABLE_END + midpoint]
    );
    assert_ne!(
        expected[TABLE_END + midpoint..],
        current[TABLE_END + midpoint..]
    );

    let load = quick_load(&owner, &[("target", &path)]);
    execute(&mut owner, load);
    assert_image(&fs::read(&path).unwrap(), &current);
    pause(&mut owner);
    finish_transfer(&mut owner, 1, Some(256));
    assert!(!owner.status().drives[0].write_failed);
    assert_image(&fs::read(&path).unwrap(), &expected);
}

#[test]
fn playback_keeps_source_bytes_until_field_end_then_publishes_to_the_original_disk() {
    for view in [
        crate::host_commands::ViewMode::Developer,
        crate::host_commands::ViewMode::ScreenOnly,
    ] {
        short_write_before_replacement(view);
    }
}

fn short_write_before_replacement(view: crate::host_commands::ViewMode) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.adf");
    let other = directory.path().join("replacement.adf");
    let mut original = extended_adf(&[(0, vec![0x5a; BYTES])]);
    let replacement = extended_adf(&[(0, vec![0xaa; BYTES])]);
    original[TABLE_END + BYTES / 2] ^= 0x81;
    fs::write(&path, &original).unwrap();
    fs::write(&other, &replacement).unwrap();

    let session = ready_session([true, false, false, false], 0);
    let index_cck = session.machine.cck;
    let mut owner =
        MachineOwner::from_debugger(*session, crate::host_commands::ViewMode::Developer);
    execute(&mut owner, file_mount(0, "source", &path));
    execute(&mut owner, read_only(0, false));
    select(&mut owner, 0, 0);
    let payload = [0x24, 0x52, 0xa4, 0x4a, 0x92, 0x28, 0x40, 0x14];
    execute(
        &mut owner,
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: u32::from(BUFFER),
            bytes: payload.to_vec(),
            restart_instruction: false,
        }),
    );
    let origin = start_write(&mut owner, 0, 4, index_cck);
    let expected_track = expected_recording(&original[TABLE_END..], &payload, origin);
    let mut expected = original.clone();
    expected[TABLE_END..].copy_from_slice(&expected_track);
    assert_ne!(expected, original);
    execute(&mut owner, HostCommand::SwitchView(view));
    let video = MachineOwner::new_video_exchange();
    owner.publish(&video).unwrap();
    let before = owner.status();
    execute(&mut owner, HostCommand::Run);
    owner.advance(1.0, || 0.0);
    assert!(owner.status().running);
    assert_eq!(owner.status().field_number, before.field_number);
    assert_eq!(
        owner.status().drives[0].activity_sequence,
        before.drives[0].activity_sequence
    );
    assert!(owner.take_closed_tracks().is_empty());
    assert_image(&fs::read(&path).unwrap(), &original);
    execute(&mut owner, HostCommand::Pause);
    let mut time = 1.0;
    while owner.status().running {
        time += 0.02;
        owner.advance(time, || 0.0);
    }
    assert!(owner.status().field_number > before.field_number);
    let closed = owner.take_closed_tracks();
    assert_eq!(closed.len(), 1);
    let track = closed.into_iter().next().unwrap();
    assert_eq!(
        (track.disk_id(), track.drive(), track.surface()),
        ("source", 0, 0)
    );
    let (send, receive) = async_channel::bounded(1);
    crate::host_media::DiskWriteService::default().submit(track, move |result| {
        send.try_send(result).unwrap();
    });
    owner.complete_disk_write(receive.recv_blocking().unwrap());
    assert_image(&fs::read(&path).unwrap(), &expected);
    execute(&mut owner, file_mount(0, "replacement", &other));
    assert_image(&fs::read(&path).unwrap(), &expected);
    assert_image(&fs::read(&other).unwrap(), &replacement);
}

#[test]
fn copies_extended_adf_surfaces_80_and_159_through_chip_ram() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.adf");
    let target = directory.path().join("target.adf");
    let source_surfaces = [(80, source_track(2_789)), (159, source_track(9_871))];
    let target_surfaces = [
        (0, vec![0x5a; BYTES]),
        (80, vec![0x6a; BYTES]),
        (159, vec![0x59; BYTES]),
    ];
    fs::write(&source, extended_adf(&source_surfaces)).unwrap();
    let mut expected = extended_adf(&target_surfaces);
    fs::write(&target, &expected).unwrap();

    for (index, (surface, source_track)) in source_surfaces.into_iter().enumerate() {
        let session = ready_session([true, true, false, false], (surface / 2) as u8);
        let index_cck = session.machine.cck;
        let mut owner =
            MachineOwner::from_debugger(*session, crate::host_commands::ViewMode::Developer);
        execute(&mut owner, file_mount(0, "source", &source));
        execute(&mut owner, file_mount(1, "target", &target));
        execute(&mut owner, read_only(1, false));

        select(&mut owner, 0, surface);
        // The last requested read word can finish with an empty Paula FIFO.
        // Reserve one word beyond the complete revolution that will be written.
        load_guest_program(&mut owner, dma_program(0x8000 | (WORDS + 1)));
        finish_transfer(&mut owner, 1, None);

        select(&mut owner, 1, surface);
        let origin = start_write(&mut owner, 1, WORDS, index_cck);
        finish_transfer(&mut owner, 2, Some(WORDS));
        assert!(!owner.status().drives[1].write_failed);

        // The declared revolution continues from the word after sync through
        // INDEX and ends with the sync word. No Chip RAM readback supplies the oracle.
        let mut stream = source_track;
        stream.rotate_left(2 * (SYNC_WORD + 1));
        let projected = expected_recording(&target_surfaces[index + 1].1, &stream, origin);
        let start = TABLE_END + (index + 1) * BYTES;
        expected[start..start + BYTES].copy_from_slice(&projected);
    }
    assert_image(&fs::read(&target).unwrap(), &expected);
}

#[test]
fn cia_selection_routes_short_chip_ram_writes_to_each_drive() {
    let mut session = ready_session([true; 4], 0);
    let index_cck = session.machine.cck;
    let mut images: [Vec<u8>; 4] = std::array::from_fn(|drive| {
        let fill = [0x55, 0x66, 0x99, 0xaa][drive];
        extended_adf(&[(0, vec![fill; BYTES])])
    });
    let formats = images
        .each_ref()
        .map(|image| RecordingFormat::from_bytes(image).unwrap());
    for (drive, image) in images.iter().enumerate() {
        session
            .machine
            .floppy
            .drive_mut(drive)
            .insert_disk(prepare_adf(image).unwrap());
    }
    session.machine.floppy.enable_floppy_recording_observer();
    for drive in 0..4 {
        cia_write(&mut session, 0xbfd100, select_level(drive, 0));
        session.machine.step_cycles(3);
        let machine = &mut session.machine;
        assert_eq!(
            machine.floppy.drives().map(|unit| unit.selected),
            std::array::from_fn(|unit| unit == drive),
            "DF{drive} selection for DMA write"
        );
        assert!(machine.floppy.drive(drive).is_ready());
        let before: [_; 4] = std::array::from_fn(|unit| machine.floppy.tracks(unit).clone());
        let payload = [
            0x24,
            0xaa,
            0x52,
            0x28,
            [0x40, 0x44, 0x48, 0x52][drive],
            0xa4,
            0x54,
            0x20,
        ];
        for (index, word) in payload.chunks_exact(2).enumerate() {
            machine.physical_memory.write_chip_word_debug(
                u32::from(BUFFER) + 2 * index as u32,
                u16::from_be_bytes([word[0], word[1]]),
            );
        }
        for (reg, value) in [
            (paula::REGISTER_DSKLEN, 0),
            (paula::REGISTER_INTREQ, 0x1002),
            (agnus::REGISTER_DSKPTH, 0),
            (agnus::REGISTER_DSKPTL, BUFFER),
            (paula::REGISTER_ADKCON, 0x8100),
            (agnus::REGISTER_DMACON, 0x8210),
            (paula::REGISTER_DSKLEN, 0xc004),
        ] {
            assert!(machine.memory_bus().write_custom_word(reg, value, "DMA"));
            machine.step_cycles(3);
        }
        assert!(machine.floppy.pins.write_enable_high);
        assert!(machine
            .memory_bus()
            .write_custom_word(paula::REGISTER_DSKLEN, 0xc004, "DMA"));
        let mut origin = None;
        session.control().run();
        for _ in 0..1_000 {
            // Drive the same short transfer through continuous and explicit Studio clocks.
            if drive % 2 == 0 {
                session.control().run_slice(1);
            } else {
                session.control().step_cck();
            }
            if !session.machine.floppy.pins.write_enable_high {
                origin.get_or_insert((session.machine.cck - index_cck) as usize % TURN_CCK);
            } else if origin.is_some() {
                break;
            }
        }
        let machine = &session.machine;
        let origin = origin.expect("The write gate never opened");
        assert!(
            machine.floppy.pins.write_enable_high,
            "The write gate never closed"
        );
        assert_eq!(
            machine.agnus.dskpt,
            u32::from(BUFFER) + payload.len() as u32
        );
        assert_ne!(machine.paula.intreqr() & 2, 0);

        for (unit, old_tracks) in before.iter().enumerate() {
            let new_tracks = machine.floppy.tracks(unit);
            if unit == drive {
                let old_tracks = old_tracks.as_ref().unwrap();
                let new_tracks = new_tracks.as_ref().unwrap();
                assert_live_raw_track(
                    serde_json::to_value(&new_tracks[0]).unwrap(),
                    &images[drive][TABLE_END..],
                    &payload,
                    origin,
                    drive,
                );
                assert!(
                    old_tracks[1..] == new_tracks[1..],
                    "DF{drive} changed a different surface"
                );
            } else {
                assert!(
                    old_tracks == new_tracks,
                    "The write to DF{drive} also changed DF{unit}"
                );
            }
        }
        let recordings = session
            .take_floppy_recordings()
            .map(|recording| formats[recording.drive()].interpret(recording));
        let [recording]: [_; 1] = recordings.try_into().unwrap();
        assert!(session.take_floppy_recordings().is_empty());
        assert_eq!(recording.drive, drive);
        let expected_track = expected_recording(&images[drive][TABLE_END..], &payload, origin);
        let mut expected = images[drive].clone();
        expected[TABLE_END..].copy_from_slice(&expected_track);
        recording.apply_to(&mut images[drive]).unwrap();
        assert_image(&images[drive], &expected);
    }
}

fn assert_live_raw_track(
    track: serde_json::Value,
    original: &[u8],
    payload: &[u8],
    origin: usize,
    drive: usize,
) {
    const NOMINAL_CELLS: u64 = 100_000;
    const ERASED: u16 = 1;
    const TRANSITION: u16 = 2;

    let raw = &track["ExtendedRaw"];
    assert_eq!(raw["bits"], BITS, "DF{drive} raw track length");
    assert_eq!(
        raw["data"],
        serde_json::to_value(original).unwrap(),
        "DF{drive} original raw track data"
    );
    let overrides = raw["overrides"].as_array().unwrap();
    assert_eq!(overrides.len(), NOMINAL_CELLS as usize);

    let duration = payload.len() * 8 * FAST_CCK;
    let mut previous_boundary = 0;
    for (cell, actual) in overrides.iter().enumerate() {
        // A cell's trailing boundary occupies slot zero in the snapshot.
        // Slots 1 onward are the CCKs after the preceding boundary.
        let boundary = ((cell as u64 + 1) * TURN_CCK as u64).div_ceil(NOMINAL_CELLS) as usize;
        let mut expected = 0;
        for tick in previous_boundary + 1..=boundary {
            let offset = (tick + TURN_CCK - origin) % TURN_CCK;
            if offset < duration {
                let sample = if offset % FAST_CCK == 0 && bit(payload, offset / FAST_CCK) {
                    TRANSITION
                } else {
                    ERASED
                };
                let slot = if tick == boundary {
                    0
                } else {
                    tick - previous_boundary
                };
                expected |= sample << (2 * slot);
            }
        }
        assert_eq!(
            actual.as_u64(),
            Some(u64::from(expected)),
            "DF{drive} live raw track cell {cell}"
        );
        previous_boundary = boundary;
    }
}

fn write_pin_tick(
    floppy: &mut machine_loop::floppy::ScheduledFloppy,
    surface: usize,
    gate: bool,
    pulse: bool,
) {
    floppy.capture_inputs(machine_loop::floppy::FloppyInputs {
        control: select_level(0, surface),
        write_enable_high: !gate,
        write_data_high: !pulse,
    });
    floppy.step_cck();
}

impl MachineOwner {
    pub(crate) fn prepare_ordered_track_fixture(path: &Path) -> (Self, Vec<u8>) {
        let mut surface = vec![0; BYTES];
        surface[0] = 0x80; // First trailing boundary after INDEX.
        surface[BYTES - 1] = 0x81; // The boundaries at -48 CCKs and at INDEX.
        let original = extended_adf(&[(0, surface.clone()), (1, surface)]);
        fs::write(path, &original).unwrap();
        let mut owner = MachineOwner::from_debugger(
            *ready_session([true, false, false, false], 0),
            crate::host_commands::ViewMode::Developer,
        );
        execute(&mut owner, file_mount(0, "source-id", path));
        execute(&mut owner, read_only(0, false));
        (owner, original)
    }

    pub(crate) fn close_two_test_writes(
        &mut self,
        original: &[u8],
        publication: Option<(async_channel::Sender<()>, async_channel::Receiver<()>)>,
    ) -> (Vec<u8>, Vec<u8>) {
        let clock = self.machine.cck;
        let floppy = &mut self.machine.floppy;
        write_pin_tick(floppy, 0, false, false);
        assert!((0..=TURN_CCK).any(|_| {
            let released = floppy.pins.index_high;
            floppy.step_cck();
            released && !floppy.pins.index_high
        }));
        // Erase the original pulse at 8. The first closed write leaves an
        // off-grid pulse at 11. A later write adds a second pulse at 23.
        for tick in 1..=12 {
            write_pin_tick(floppy, 0, true, tick == 11);
        }
        write_pin_tick(floppy, 0, false, false);
        for tick in 14..=24 {
            write_pin_tick(floppy, 0, true, tick == 23);
        }
        write_pin_tick(floppy, 0, false, false);
        floppy.rebase_cck(clock);
        self.stage_disk_writes();
        let events = &self.disks.staged;
        assert_eq!(events.len(), 2);
        let far = ((BITS - 7) * TURN_CCK).div_ceil(BITS) as u32;
        assert_eq!(events[0].impulse_positions(), &[0, 11, far]);
        assert_eq!(events[1].impulse_positions(), &[0, 11, 23, far]);
        assert_eq!(events[0].mount_id(), events[1].mount_id());
        for event in events {
            assert_eq!(
                (event.disk_id(), event.drive(), event.surface()),
                ("source-id", 0, 0)
            );
            assert_eq!(
                event.clock_hz(),
                config::VideoStandard::Pal.color_clock_hz()
            );
        }
        let mut first = original.to_vec();
        set_bit(&mut first[TABLE_END..], 0, false);
        set_bit(&mut first[TABLE_END..], raw_bit_nearest(11), true);
        let mut second = first.clone();
        set_bit(&mut second[TABLE_END..], raw_bit_nearest(23), true);
        assert_ne!(original[TABLE_END], first[TABLE_END]);
        assert_ne!(first[TABLE_END], second[TABLE_END]);
        if let Some((started, release)) = publication {
            for track in &mut self.disks.staged {
                track.publication = Some((started.clone(), release.clone()));
            }
        }
        (first, second)
    }
}

fn ordered_track_fixture(path: &Path) -> (MachineOwner, Vec<u8>, Vec<u8>, Vec<u8>) {
    let (mut owner, original) = MachineOwner::prepare_ordered_track_fixture(path);
    let (first, second) = owner.close_two_test_writes(&original, None);
    owner.collect_disk_writes();
    assert_eq!(owner.disks.ready.len(), 2);
    (owner, original, first, second)
}

#[test]
fn read_only_ends_effective_writing_while_the_original_file_settles() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.adf");
    let (mut owner, original) = MachineOwner::prepare_ordered_track_fixture(&path);
    execute(&mut owner, HostCommand::Run);
    let floppy = &mut owner.machine.floppy;
    write_pin_tick(floppy, 0, false, false);
    assert!((0..=TURN_CCK).any(|_| {
        let released = floppy.pins.index_high;
        floppy.step_cck();
        released && !floppy.pins.index_high
    }));
    for tick in 1..=12 {
        write_pin_tick(floppy, 0, true, tick == 11);
    }
    assert!(!floppy.pins.write_enable_high && !floppy.drive(0).write_protected);
    owner.collect_disk_writes();
    assert!(owner.take_closed_tracks().is_empty());

    let command = read_only(0, true);
    assert!(!owner.prepare_disk_command(&command));
    assert!(owner.status().drives[0].inserted && owner.status().running);
    assert!(owner.status().drives[0].write_access);
    assert_image(&fs::read(&path).unwrap(), &original);

    // Continue delivery of an asserted gate before allowing storage to finish.
    // The extra pulse would be recorded if the drive merely cut the journal.
    let floppy = &mut owner.machine.floppy;
    for tick in 13..=24 {
        write_pin_tick(floppy, 0, true, tick == 23);
    }
    assert!(!floppy.pins.write_enable_high && floppy.drive(0).write_protected);
    write_pin_tick(floppy, 0, false, false);
    owner.collect_disk_writes();
    assert_eq!(owner.disks.ready.len(), 1);
    let closed = &owner.disks.ready[0];
    let far = ((BITS - 7) * TURN_CCK).div_ceil(BITS) as u32;
    assert_eq!(closed.impulse_positions(), &[0, 11, far]);
    assert_eq!(
        (closed.disk_id(), closed.drive(), closed.surface()),
        ("source-id", 0, 0)
    );
    let closed = owner.take_closed_tracks().pop().unwrap();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let mut storage = crate::host_media::DiskWriteService::default();
    storage.submit(closed, move |outcome| {
        let _ = send.try_send(outcome);
    });
    owner.complete_disk_write(
        receive
            .recv_timeout(Duration::from_secs(10))
            .expect("The original disk write did not settle"),
    );
    assert!(
        owner.prepare_disk_command(&command),
        "The command still waits after settlement"
    );
    owner
        .execute(owner.status().request(1, command))
        .value
        .unwrap();
    owner.collect_disk_writes();
    assert!(owner.take_closed_tracks().is_empty());
    assert!(owner.status().drives[0].inserted);
    assert!(owner.status().drives[0].read_only);
    assert!(owner.machine.floppy.drive(0).write_protected);
    assert!(owner.take_storage_reports().is_empty());
    let mut expected = original.clone();
    set_bit(&mut expected[TABLE_END..], 0, false);
    set_bit(&mut expected[TABLE_END..], raw_bit_nearest(11), true);
    assert_image(&fs::read(&path).unwrap(), &expected);
}

#[test]
fn plain_eject_invalidates_a_recording_before_host_delivery() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.adf");
    let (mut owner, original, first, _) = ordered_track_fixture(&path);
    assert_ne!(original, first);
    owner
        .execute(owner.status().request(1, HostCommand::Run))
        .value
        .unwrap();
    let mut tracks = owner.take_closed_tracks().into_iter();
    let closed = tracks.next().unwrap();
    assert_eq!(
        (closed.disk_id(), closed.drive(), closed.surface()),
        ("source-id", 0, 0)
    );
    let command = HostCommand::MountDisk {
        drive: 0,
        bytes: None,
        disk_id: None,
        name: None,
        file: None,
        read_only: true,
    };
    assert!(
        owner.prepare_disk_command(&command),
        "Eject waited for a recording the host had not received"
    );
    let reply = owner.execute(owner.status().request(1, command));
    reply.value.unwrap();
    assert!(reply.status.running && !reply.status.drives[0].inserted);
    assert!(reply.status.drives[0].read_only && !reply.status.drives[0].write_access);
    assert!(owner.take_storage_reports().is_empty());

    let (send, receive) = std::sync::mpsc::sync_channel(2);
    let mut storage = crate::host_media::DiskWriteService::default();
    for closed in std::iter::once(closed).chain(tracks) {
        let send = send.clone();
        storage.submit(closed, move |outcome| send.send(outcome).unwrap());
    }
    for _ in 0..2 {
        owner.complete_disk_write(receive.recv_timeout(Duration::from_secs(10)).unwrap());
    }
    let reports = owner.take_storage_reports();
    assert_eq!(reports.len(), 2);
    for failure in reports {
        assert_eq!(failure.drive, Some(0));
        assert_eq!(failure.medium.as_deref(), Some("original.adf"));
        assert_eq!(
            failure.cause,
            "The original disk mount is no longer authorized"
        );
        assert_eq!(
            failure.outcome,
            crate::host_commands::StorageOutcome::NotPublished
        );
    }
    assert_image(&fs::read(&path).unwrap(), &original);
    assert!(competing_writer(&path).is_ok());
}

fn wait_for_publication(started: &async_channel::Receiver<()>, milestone: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Err(error) = started.try_recv() {
        assert!(
            error == async_channel::TryRecvError::Empty && Instant::now() < deadline,
            "{milestone}: {error}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn pending_publication_and_late_event_report_only_the_original_mount() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.adf");
    let other = dir.path().join("replacement.adf");
    let (mut owner, original, _, _) = ordered_track_fixture(&path);
    let replacement = extended_adf(&[(0, vec![0x22; BYTES])]);
    fs::write(&other, &replacement).unwrap();
    let (started, observed) = async_channel::bounded(1);
    let (release, proceed) = async_channel::bounded(1);
    owner.disks.ready[0].publication = Some((started, proceed));
    let mut runtime = start_floppy_log(owner, dir.path());
    wait_for_publication(&observed, "The original disk write attempt did not start");
    let reply = runtime_reply(&mut runtime, file_mount(0, "replacement-id", &other));
    reply.value.unwrap();
    assert!(reply.status.drives[0].inserted);
    assert_image(&fs::read(&path).unwrap(), &original);
    assert_image(&fs::read(&other).unwrap(), &replacement);
    release.send_blocking(()).unwrap();
    let log = finish_floppy_log(runtime, dir.path());
    let line = "Write disk recording | DF0 | original.adf | The original disk mount is no longer authorized | The update did not reach storage.";
    assert_eq!(log.lines().collect::<Vec<_>>(), [line, line]);
    assert_image(&fs::read(&path).unwrap(), &original);
    assert_image(&fs::read(&other).unwrap(), &replacement);
}

#[cfg(windows)]
#[test]
fn a_later_complete_surface_publishes_changes_still_present_after_a_failed_rename() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.adf");
    let (mut owner, original, _, both_changes) = ordered_track_fixture(&path);
    let mut tracks = owner.take_closed_tracks().into_iter();
    let block_rename = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    let mut storage = crate::host_media::DiskWriteService::default();
    let (send, receive) = async_channel::bounded(2);
    let first = send.clone();
    storage.submit(tracks.next().unwrap(), move |result| {
        first.try_send(result).unwrap();
    });
    owner.complete_disk_write(receive.recv_blocking().unwrap());
    assert_image(&fs::read(&path).unwrap(), &original);
    let failures = owner.take_storage_reports();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].drive, Some(0));
    assert_eq!(failures[0].medium.as_deref(), Some("first.adf"));
    assert_eq!(
        failures[0].outcome,
        crate::host_commands::StorageOutcome::NotPublished
    );
    assert_eq!(failures[0].operation, "Publish disk recording");
    drop(block_rename);
    storage.submit(tracks.next().unwrap(), move |result| {
        send.try_send(result).unwrap();
    });
    owner.complete_disk_write(receive.recv_blocking().unwrap());
    assert!(tracks.next().is_none());
    assert!(receive.try_recv().is_err());
    assert!(owner.take_storage_reports().is_empty());
    assert_image(&fs::read(&path).unwrap(), &both_changes);
}

#[test]
fn subcell_change_acknowledges_original_bytes_without_publishing_a_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unchanged.adf");
    let (mut owner, _, _, committed) = ordered_track_fixture(&path);
    assert_eq!(settle_delivered(&mut owner), 2);
    assert_image(&fs::read(&path).unwrap(), &committed);
    let floppy = &mut owner.machine.floppy;
    assert!((0..=TURN_CCK).any(|_| {
        let released = floppy.pins.index_high;
        floppy.step_cck();
        released && !floppy.pins.index_high
    }));
    // Both positions map to the same trailing boundary on this file's grid.
    assert_eq!(raw_bit_nearest(11), raw_bit_nearest(12));
    for tick in 1..=13 {
        write_pin_tick(floppy, 0, true, tick == 12);
    }
    write_pin_tick(floppy, 0, false, false);
    owner.collect_disk_writes();
    assert_eq!(owner.disks.ready.len(), 1);
    assert!(owner.disks.ready[0].impulse_positions().contains(&12));
    let (publish, started) = async_channel::bounded(1);
    let (allow, release) = async_channel::bounded(1);
    allow.try_send(()).unwrap();
    owner.disks.ready[0].publication = Some((publish, release));
    assert_eq!(settle_delivered(&mut owner), 1);
    assert!(owner.take_storage_reports().is_empty());
    assert!(started.try_recv().is_err());
    assert_image(&owner.sources.disks[0].as_ref().unwrap().bytes, &committed);
    assert_image(&fs::read(&path).unwrap(), &committed);
}

#[test]
fn completed_original_write_and_later_stale_event_cannot_update_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.adf");
    let other = dir.path().join("second.adf");
    let (mut owner, _, first, _) = ordered_track_fixture(&path);
    let replacement = extended_adf(&[(0, vec![0x42; BYTES])]);
    fs::write(&other, &replacement).unwrap();
    let mut tracks = owner.take_closed_tracks().into_iter();
    let mut storage = crate::host_media::DiskWriteService::default();
    let (sent, receive) = async_channel::bounded(2);
    let send = sent.clone();
    storage.submit(tracks.next().unwrap(), move |outcome| {
        send.try_send(outcome).unwrap();
    });
    let completed = receive.recv_blocking().unwrap();
    assert!(completed.result.is_ok());
    assert_image(&fs::read(&path).unwrap(), &first);
    execute(&mut owner, file_mount(0, "new-disk-id", &other));
    storage.submit(tracks.next().unwrap(), move |outcome| {
        sent.try_send(outcome).unwrap();
    });
    owner.complete_disk_write(receive.recv_blocking().unwrap());
    // The later stale result arrived first. Release the two original outcomes
    // in closure order and leave the replacement's bytes and access alone.
    assert!(owner.take_storage_reports().is_empty());
    owner.complete_disk_write(completed);
    let failures = owner.take_storage_reports();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].medium.as_deref(), Some("first.adf"));
    assert_eq!(failures[0].drive, Some(0));
    assert_eq!(
        failures[0].outcome,
        crate::host_commands::StorageOutcome::NotPublished
    );
    assert!(failures[0].cause.contains("original disk mount"));
    assert!(!owner.status().drives[0].write_failed);
    assert_image(
        &owner.sources.disks[0].as_ref().unwrap().bytes,
        &replacement,
    );
    assert_image(&fs::read(&path).unwrap(), &first);
    assert_image(&fs::read(&other).unwrap(), &replacement);
}

#[test]
fn a_new_surface_has_its_own_track_id_and_open_gate_survives_stopped_inspection() {
    let dir = tempfile::tempdir().unwrap();
    let (mut owner, _, _, _) = ordered_track_fixture(&dir.path().join("two-heads.adf"));
    let first_mount = owner.disks.ready[0].mount_id();
    let floppy = &mut owner.machine.floppy;
    write_pin_tick(floppy, 1, false, false);
    assert!((0..=TURN_CCK).any(|_| {
        let released = floppy.pins.index_high;
        floppy.step_cck();
        released && !floppy.pins.index_high
    }));
    for tick in 1..=12 {
        write_pin_tick(floppy, 1, true, tick == 11);
    }
    let before = owner.status().cck;
    owner.collect_disk_writes();
    assert_eq!(owner.status().cck, before);
    assert_eq!(owner.disks.ready.len(), 2);
    for tick in 13..=24 {
        write_pin_tick(&mut owner.machine.floppy, 1, true, tick == 23);
    }
    write_pin_tick(&mut owner.machine.floppy, 1, false, false);
    owner.collect_disk_writes();
    let events = owner.take_closed_tracks();
    assert_eq!(
        events
            .iter()
            .map(|event| event.surface())
            .collect::<Vec<_>>(),
        [0, 0, 1]
    );
    let far = ((BITS - 7) * TURN_CCK).div_ceil(BITS) as u32;
    assert_eq!(events[0].impulse_positions(), &[0, 11, far]);
    assert_eq!(events[1].impulse_positions(), &[0, 11, 23, far]);
    assert_eq!(events[2].impulse_positions(), &[0, 11, 23, far]);
    assert!(events.iter().all(|event| event.mount_id() == first_mount
        && event.disk_id() == "source-id"
        && event.drive() == 0));
    assert!(owner.take_closed_tracks().is_empty());
}
