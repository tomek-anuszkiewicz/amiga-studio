//! Prepared magnetic transitions through Paula, DMAL, Agnus and Chip RAM.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "floppy_media_dma/connector_delivery.rs"]
mod connector_delivery;
#[path = "floppy_media_dma/fixture.rs"]
mod fixture;
#[path = "../../floppy/tests/support/magnetic_storage.rs"]
mod magnetic_storage;
#[path = "floppy_media_dma/patterns.rs"]
mod patterns;
#[path = "floppy_media_dma/track_transfers.rs"]
mod track_transfers;
use config::VideoStandard;
use fixture::*;
use machine_loop::{emulator_loop::MAX_FRAME_SLICE_CCK, A500Machine, A500State};
use magnetic_storage::magnetic_storage_bytes;

#[test]
fn headless_slices_advance_every_clock_and_deliver_every_gate_once() {
    let standard = VideoStandard::Pal;
    let empty = floppy::FloppyDisk::from_tracks(vec![floppy::Track::silent(); 160]).unwrap();
    let mut observed = mounted(standard, 0, empty);
    observed.cpu.state.set_stopped(true);
    observed.run();
    let mut unobserved = observed.clone();
    observed.floppy.enable_floppy_recording_observer();
    let gate_inputs = |machine: &mut A500Machine, tick| {
        machine.floppy.capture_inputs(floppy::FloppyInputs {
            control: if tick % 2 == 1 { 0x77 } else { 0x73 },
            write_enable_high: tick == 25,
            write_data_high: false,
        });
    };
    let origin = observed.cck;
    let run_burst = |machine: &mut A500Machine, start| {
        for tick in 1..=25 {
            gate_inputs(machine, tick);
            assert_eq!(machine.run_slice(1), 0);
            assert_eq!(machine.cck, origin + u64::from(start + tick));
        }
        assert!(machine.running);
    };
    run_burst(&mut observed, 0);
    run_burst(&mut unobserved, 0);
    let first = observed.floppy.take_floppy_recordings();
    assert!(unobserved.floppy.take_floppy_recordings().is_empty());

    let second_start = 2 * MAX_FRAME_SLICE_CCK as u32 + 25;
    observed.step_cycles(u64::from(second_start - 25));
    unobserved.step_cycles(u64::from(second_start - 25));
    run_burst(&mut observed, second_start);
    run_burst(&mut unobserved, second_start);
    assert_eq!(observed.save_state(), unobserved.save_state());
    let second = observed.floppy.take_floppy_recordings();
    assert!(observed.floppy.take_floppy_recordings().is_empty());
    assert!(unobserved.floppy.take_floppy_recordings().is_empty());

    let inspect = |gate: &mut floppy::MagneticRecording<'_>| {
        let tick = gate.first_tick();
        let clock_hz = gate.clock_hz();
        let track = gate.track();
        (
            gate.drive(),
            gate.surface(),
            tick,
            gate.count(),
            gate.sample(0),
            (1..=24)
                .chain(second_start + 1..=second_start + 24)
                .filter(|&angle| track.pulse_at(angle, clock_hz))
                .collect::<Vec<_>>(),
        )
    };
    let first_tick = |tick| (1..=24).filter(move |angle| angle % 2 == tick % 2);
    let expected_first: Vec<_> = (1..=24)
        .map(|tick| {
            let side = usize::from(tick % 2 == 0);
            let pulses: Vec<_> = first_tick(tick)
                .take_while(|&angle| angle <= tick)
                .collect();
            (0, side, tick, 1, (false, true), pulses)
        })
        .collect();
    let expected_second: Vec<_> = (1..=24)
        .map(|tick| {
            let side = usize::from(tick % 2 == 0);
            let pulses: Vec<_> = first_tick(tick)
                .chain(
                    first_tick(tick)
                        .take_while(|&angle| angle <= tick)
                        .map(|angle| second_start + angle),
                )
                .collect();
            (0, side, second_start + tick, 1, (false, true), pulses)
        })
        .collect();
    assert_eq!(first.map(inspect), expected_first);
    assert_eq!(second.map(inspect), expected_second);
}

#[test]
fn final_header_word_depends_on_pending_disk_words() {
    let standard = VideoStandard::Pal;
    let ready = mounted(standard, 1, common::nominal_disk());
    for (phase, pending, expected_pointer) in [(0, 1, 0x2008), (140, 0, 0x2006)] {
        let mut m = ready.clone();
        // The preceding header word ends at bit 96 from INDEX.
        m.memory_bus.agnus.hpos = sector_dma_phase(standard, phase, 96);
        for address in (0x2000..=0x2008).step_by(2) {
            m.memory_bus.memory.write_chip_word_debug(address, 0xdead);
        }
        start_dma(&mut m, 0x2000, 0x8004, 0x4489);
        // The final header byte changes from $55 to $29 regardless of DMA admission.
        let mut saw_final_byte = false;
        let mut completions = 0;
        for _ in 0..1_200 {
            let prior_byte = m.memory_bus.paula.peek_dskbytr() as u8;
            let prior_words = m.memory_bus.paula.disk.buffered_words();
            let prior_pointer = m.memory_bus.agnus.dskpt;
            let block_set = m.memory_bus.paula.intreqr() & 2 != 0;
            m.step_cck();
            if prior_byte == 0x55 && m.memory_bus.paula.peek_dskbytr() as u8 == 0x29 {
                assert!(!saw_final_byte);
                saw_final_byte = true;
                assert_eq!(prior_words, pending);
                assert_eq!(prior_pointer, 0x2006 - 2 * pending as u32);
                assert_eq!(
                    m.memory_bus.agnus.dskpt, prior_pointer,
                    "no concurrent RAM grant"
                );
                assert_eq!(
                    m.memory_bus.paula.disk.buffered_words(),
                    if pending == 0 { 0 } else { 2 }
                );
                assert_eq!(m.memory_bus.paula.intreqr() & 2 != 0, pending == 0);
            }
            if !block_set && m.memory_bus.paula.intreqr() & 2 != 0 {
                completions += 1;
                assert!(saw_final_byte);
                assert_eq!(m.memory_bus.agnus.dskpt, expected_pointer);
                assert!(m.memory_bus.paula.set_intreq(2));
            }
        }
        assert!(saw_final_byte);
        assert_eq!(completions, 1);
        assert!(!m.memory_bus.paula.dma_active);
        assert_eq!(m.memory_bus.agnus.dskpt, expected_pointer);
        assert_eq!(m.memory_bus.paula.intreqr() & 2, 0);
        let words = [0x2000, 0x2002, 0x2004, 0x2006, 0x2008]
            .map(|address| m.memory_bus.memory.read_chip_word_debug(address));
        let final_word = if pending == 0 { 0xdead } else { 0x5529 };
        assert_eq!(words, [0x4489, 0x552a, 0xaaa5, final_word, 0xdead]);
    }
}

#[test]
fn chip_ram_write_pulses_survive_serialization_and_read_back_at_their_recorded_spacing() {
    let words = [
        0xaaaa, 0x5224, 0x9254, 0xaa49, 0x24a9, 0x2a52, 0x492a, 0x9292,
    ];
    let mut machine = mounted(VideoStandard::Pal, 0, common::nominal_disk());
    for (i, word) in words.into_iter().enumerate() {
        machine
            .memory_bus
            .memory
            .write_chip_word_debug(0x2000 + 2 * i as u32, word);
    }
    start_dma(&mut machine, 0x2000, 0xc008, 0x5224);
    for _ in 0..1000 {
        machine.step_cck();
        if machine.memory_bus.paula.pins.disk_write_enable {
            break;
        }
    }
    assert!(
        machine.memory_bus.paula.pins.disk_write_enable && machine.floppy.pins.write_enable_high
    );
    let json = serde_json::to_string(&machine.save_state()).unwrap();
    let mut restored = A500Machine::new(config::A500Config::default());
    restored.load_state(&serde_json::from_str(&json).unwrap());
    let mut gate_open_ticks = 0;
    for _ in 0..2000 {
        machine.step_cck();
        restored.step_cck();
        assert_eq!(machine.floppy.pins, restored.floppy.pins);
        assert_eq!(
            machine.memory_bus.agnus.dskpt,
            restored.memory_bus.agnus.dskpt
        );
        assert_eq!(
            machine.memory_bus.paula.dma_active,
            restored.memory_bus.paula.dma_active
        );
        gate_open_ticks += usize::from(!machine.floppy.pins.write_enable_high);
    }
    assert_eq!(gate_open_ticks, words.len() * 16 * 7);
    assert_eq!(machine.memory_bus.agnus.dskpt, 0x2010);
    assert_eq!(machine.memory_bus.paula.dsklen & 0x3fff, 0);
    assert_eq!(machine.memory_bus.paula.interrupts.intreq & 2, 2);
    assert_eq!(machine.save_state(), restored.save_state());
    assert!(restored.memory_bus.paula.set_intreq(0x1002));
    restored.step_cycles(3);
    assert_eq!(restored.memory_bus.paula.interrupts.intreq & 0x1002, 0);
    // Start at sector zero again. Only the guest write contains the C2 sync.
    align_to_index(&mut restored, VideoStandard::Pal);
    restored
        .memory_bus
        .memory
        .write_chip_word_debug(0x400c, 0xdead);
    assert_eq!(restored.memory_bus.paula.interrupts.intreq & 2, 0);
    start_dma(&mut restored, 0x4000, 0x8006, 0x5224);
    let returned: Vec<_> = complete(&mut restored)
        .into_iter()
        .map(|(_, word)| word)
        .collect();
    assert_eq!(returned, words[2..]);
    assert_eq!(restored.memory_bus.agnus.dskpt, 0x400c);
    assert_eq!(
        restored.memory_bus.memory.read_chip_word_debug(0x400c),
        0xdead
    );
    assert_eq!(restored.memory_bus.paula.dsklen & 0x3fff, 0);
    assert_eq!(restored.memory_bus.paula.interrupts.intreq & 0x1002, 0x1002);
}

#[test]
fn reset_cancels_active_dma_but_preserves_media_without_false_completion() {
    let mut m = mounted(VideoStandard::Pal, 0, common::nominal_disk());
    m.memory_bus.agnus.hpos = 120;
    start_dma(&mut m, 0x2000, 0x8000 | 24, 0x4489);
    while m.memory_bus.agnus.dskpt < 0x2006 {
        m.step_cck();
    }
    m.floppy.capture_inputs(floppy::FloppyInputs {
        control: 0x74,
        write_data_high: false,
        write_enable_high: false,
    });
    let mut cold = m.clone();
    cold.reset();
    m.reset_warm();
    for machine in [&mut cold, &mut m] {
        machine.cpu.state.set_stopped(true);
        assert!(machine.floppy.drive(0).disk_inserted);
        assert!(!machine.floppy.drive(0).motor_on);
        machine.step_cycles(1000);
        assert_eq!(machine.memory_bus.agnus.dskpt, 0);
        assert!(!machine.memory_bus.paula.dma_active);
        assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 0);
        assert_eq!(machine.memory_bus.paula.interrupts.intreq & 0x1002, 0);
        assert!(machine.floppy.pins.write_enable_high && machine.floppy.pins.index_high);
    }
    assert_eq!(cold.floppy, m.floppy);
}

#[test]
fn cia_step_during_a_read_silences_pulses_until_the_new_cylinder_settles() {
    const TRACK_BITS: u64 = 100_000;
    const TRACK_BYTES: usize = TRACK_BITS as usize / 8;
    const HEAD_ARRIVAL: u64 = 10_641;
    const READ_ELIGIBLE: u64 = HEAD_ARRIVAL + 53_204;
    const CLEAR_SYNC: u64 = 16 * 8 + 1;
    const SYNC_REQUEST: u16 = 0x1000;
    const CIAB_PRB: u32 = config::cia_reg::cia_b::REGISTER_PRB;

    // The unselected side of cylinder 0 and later surfaces are silent.
    let blank = floppy::Track::silent();
    let mut tracks = vec![blank; 160];
    for (surface, byte) in [(0, 0xff), (2, 0x88)] {
        tracks[surface] =
            floppy::Track::from_packed_revolution(100_000, vec![byte; TRACK_BYTES]).unwrap();
    }
    let disk = floppy::FloppyDisk::from_tracks(tracks).unwrap();
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, disk);
    assert!(!m.floppy.pins.index_high);
    let index_cck = m.cck;
    let turn_cck = u64::from(standard.color_clock_hz() / 5);
    let boundary = |bit: u64| ((bit + 1) * turn_cck).div_ceil(TRACK_BITS);
    assert!(m.memory_bus.paula.set_adkcon(0x8100));
    assert!(m.memory_bus.paula.set_dsksync(0x0001));

    m.step_cycles(boundary(0));
    assert!(!m.floppy.pins.read_data_high);
    assert!(m.memory_bus.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.floppy.pins.read_data_high);
    assert!(!m.memory_bus.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.memory_bus.paula.pins.disk_read_high);
    m.step_cycles(index_cck + boundary(17) + 4 - m.cck);
    assert_eq!(m.memory_bus.paula.read_dskbytr() & 0x80ff, 0x80ff);
    assert_eq!(m.memory_bus.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);

    common::cia::write_byte(&mut m, CIAB_PRB, 0x75); // Set the direction inward.
    m.step_cycles(10);
    common::cia::write_byte(&mut m, CIAB_PRB, 0x74);
    m.step_cycles(10);

    // At this E-clock phase, releasing STEP reaches the drive six CCKs later.
    // Delay by whole E-clock periods so the first eligible CCK has a $88 pulse.
    let earliest_read = m.cck - index_cck + 6 + READ_ELIGIBLE - 1;
    let first_bit = (0..TRACK_BITS)
        .step_by(4) // $88 records a transition on bits 0 and 4 of every byte.
        .find(|&bit| {
            let angle = boundary(bit);
            angle >= earliest_read && (angle - earliest_read) % 5 == 0
        })
        .expect("seek stays within the starting revolution");
    let first_pulse = boundary(first_bit);
    let second_pulse = boundary(first_bit + 4);
    m.step_cycles(first_pulse - earliest_read);
    common::cia::write_byte(&mut m, CIAB_PRB, 0x75);
    assert_eq!(m.floppy.pins.control_input, 0x74);
    assert!(m.floppy.drive(0).is_disk_changed());
    let last_old_pin_high = m.floppy.pins.read_data_high;

    // The delivered rising STEP counts as tick one. Rotation continues from INDEX.
    let step_angle = m.cck + 1 - index_cck;
    assert_eq!(first_pulse, step_angle + READ_ELIGIBLE - 1);

    for angle in step_angle..=second_pulse + 4 {
        let tick = angle - step_angle + 1;
        m.step_cck();
        assert_eq!(m.floppy.pins.control_input, 0x75, "travel tick {tick}");
        assert!(!m.floppy.drive(0).is_disk_changed(), "travel tick {tick}");
        assert_eq!(
            m.floppy.drive(0).cylinder,
            u8::from(tick >= HEAD_ARRIVAL),
            "travel tick {tick}"
        );
        assert_eq!(
            m.memory_bus.cia_a.pins.port_a_input & 0x20,
            0,
            "READY at travel tick {tick}"
        );

        assert_eq!(
            m.floppy.pins.read_data_high,
            angle != first_pulse && angle != second_pulse,
            "drive at travel tick {tick}"
        );
        let paula_pin_high = if tick == 1 {
            last_old_pin_high
        } else {
            angle != first_pulse + 1 && angle != second_pulse + 1
        };
        assert_eq!(
            m.memory_bus.paula.pins.disk_read_high, paula_pin_high,
            "Paula at travel tick {tick}"
        );
        assert_eq!(
            m.memory_bus.paula.peek_dskbytr() & 0x1000 != 0,
            (first_pulse + 4..first_pulse + 11).contains(&angle),
            "WORDEQUAL at travel tick {tick}"
        );
        if tick == CLEAR_SYNC {
            assert_eq!(m.memory_bus.paula.peek_dskbytr() & 0x80ff, 0x8000);
            assert_eq!(m.memory_bus.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);
            assert!(m.memory_bus.paula.set_intreq(SYNC_REQUEST));
        }
        if tick > CLEAR_SYNC {
            assert_eq!(
                m.memory_bus.paula.intreqr() & SYNC_REQUEST != 0,
                angle >= first_pulse + 4,
                "DSKSYN at travel tick {tick}"
            );
        }
    }
    assert!(!m.memory_bus.paula.dma_active);
}

#[test]
fn raw_track_byte_ready_follows_declared_timing_in_pal_and_ntsc() {
    const SYNC: u16 = 0x5125;
    let payload: Vec<u8> = [0x49, 0x51].repeat(16);
    for (standard, turn, intervals) in [
        (VideoStandard::Pal, 709_379_u64, [1759, 1745, 1711]),
        (VideoStandard::Ntsc, 715_909_u64, [1776, 1761, 1727]),
    ] {
        for (bits, expected_interval) in [99_995_u32, 100_807, 102_807].into_iter().zip(intervals) {
            let mut data = vec![0_u8; bits.div_ceil(8) as usize];
            pack_bytes(
                &mut data,
                19,
                SYNC.to_be_bytes()
                    .into_iter()
                    .chain(payload.iter().copied()),
            );
            let raw = floppy::Track::from_packed_revolution(bits, data).unwrap();
            let mut tracks = vec![floppy::Track::silent(); 160];
            tracks[0] = raw;
            let mut m = mounted(
                standard,
                0,
                floppy::FloppyDisk::from_tracks(tracks).unwrap(),
            );
            assert!(!m.floppy.pins.index_high);
            assert!(m.memory_bus.paula.set_dsksync(SYNC));
            assert!(m.memory_bus.paula.set_adkcon(0x8500)); // Set WORDSYNC and FAST.
            let at = |position: u64| (position * turn).div_ceil(u64::from(bits)) + 4;
            let index_cck = m.cck;
            m.step_cycles(at(35));
            m.memory_bus.paula.read_dskbytr();
            assert_ne!(
                m.memory_bus.paula.intreqr() & 0x1000,
                0,
                "sync at {standard:?}, {bits} bits"
            );
            let observed = sample_byte_ready(&mut m, index_cck + at(291));
            let expected: Vec<_> = payload
                .iter()
                .copied()
                .enumerate()
                .map(|(index, byte)| (index_cck + at(43 + 8 * index as u64), byte))
                .collect();
            assert_eq!(observed, expected, "{standard:?}, {bits} bits");
            assert_eq!(observed[31].0 - observed[0].0, expected_interval);
            assert!(!m.memory_bus.paula.dma_active);
        }
    }
}

fn pack_bytes(track: &mut [u8], start: usize, source: impl IntoIterator<Item = u8>) {
    for (offset, byte) in source.into_iter().enumerate() {
        for bit in 0..8 {
            let position = start + 8 * offset + bit;
            track[position / 8] |= ((byte >> (7 - bit)) & 1) << (7 - position % 8);
        }
    }
}

fn sample_byte_ready(m: &mut A500Machine, through_cck: u64) -> Vec<(u64, u8)> {
    let mut observed = Vec::new();
    while m.cck < through_cck {
        m.step_cck();
        let value = m.memory_bus.paula.read_dskbytr();
        if value & 0x8000 != 0 {
            observed.push((m.cck, value as u8));
        }
    }
    observed
}

#[test]
fn raw_pal_track_delivers_index_transitions_and_recovers_bytes_at_variable_intervals() {
    const BITS: usize = 100_444;
    const TURN: u64 = 709_379;
    const SYNC: u16 = 0x5125;
    const BYTE_COUNT: usize = 1_025;
    const PATTERN: [u8; 2] = [0xaa, 0x92];
    let payload: Vec<_> = PATTERN.into_iter().cycle().take(BYTE_COUNT).collect();
    let mut packed = vec![0; BITS.div_ceil(8)];
    for (byte, value) in SYNC
        .to_be_bytes()
        .into_iter()
        .chain(payload.iter().copied())
        .enumerate()
    {
        for bit in 0..8 {
            // Sync starts sixteen cells before the first pattern bit, which
            // is the cell ending at INDEX.
            let position = (BITS - 17 + byte * 8 + bit) % BITS;
            packed[position / 8] |= ((value >> (7 - bit)) & 1) << (7 - position % 8);
        }
    }
    let mut tracks = vec![floppy::Track::silent(); 160];
    tracks[0] = floppy::Track::from_packed_revolution(BITS as u32, packed).unwrap();
    let mut m = mounted(
        VideoStandard::Pal,
        0,
        floppy::FloppyDisk::from_tracks(tracks).unwrap(),
    );
    assert!(m.memory_bus.paula.set_dsksync(SYNC));
    assert!(m.memory_bus.paula.set_adkcon(0x8500));
    // With the board running, observe the last few cells before the wrap.
    const BEFORE_INDEX: u32 = 160;
    advance_drive_clock(&mut m, TURN as u32 - BEFORE_INDEX);
    let at = |offset: u64| (offset * TURN).div_ceil(BITS as u64);
    let index = m.cck + u64::from(BEFORE_INDEX);
    let end = at((BYTE_COUNT * 8 - 1) as u64) + 6;
    let known_ones = [0, 2, 4, 6, 8, 11, 14];
    let positions: Vec<_> = (0..BYTE_COUNT.div_ceil(2) as u64)
        .flat_map(|pair| known_ones.map(|bit| pair * 16 + bit))
        .filter(|&bit| bit < (BYTE_COUNT * 8) as u64)
        .collect();
    let expected_pulses: Vec<_> = positions.iter().copied().map(at).collect();
    assert_eq!(
        &expected_pulses[..15],
        &[0, 15, 29, 43, 57, 78, 99, 113, 128, 142, 156, 170, 191, 212, 226]
    );
    let mut observed_pulses = Vec::new();
    let mut received_pulses = Vec::new();
    let mut observed_bytes = Vec::new();
    while m.cck < index + end {
        let released = m.floppy.pins.index_high;
        m.step_cck();
        let byte = m.memory_bus.paula.read_dskbytr();
        if m.cck < index {
            assert!(m.floppy.pins.index_high);
            continue;
        }
        let tick = m.cck - index;
        if tick == 0 {
            assert!(released && !m.floppy.pins.index_high);
            assert_ne!(
                m.memory_bus.paula.intreqr() & 0x1000,
                0,
                "sync before INDEX"
            );
        }
        if !m.floppy.pins.read_data_high {
            observed_pulses.push(tick);
        }
        if !m.memory_bus.paula.pins.disk_read_high {
            received_pulses.push(tick);
        }
        if byte & 0x8000 != 0 {
            observed_bytes.push((tick, byte as u8));
        }
    }
    assert_eq!(observed_pulses, expected_pulses);
    assert_eq!(
        received_pulses,
        observed_pulses
            .iter()
            .map(|tick| tick + 1)
            .collect::<Vec<_>>()
    );
    assert!(observed_pulses.windows(2).all(|pair| pair[1] > pair[0] + 1));
    for gap in [14, 15] {
        assert!(positions
            .windows(2)
            .zip(observed_pulses.windows(2))
            .any(|(bits, clocks)| { bits[1] - bits[0] == 2 && clocks[1] - clocks[0] == gap }));
    }
    for (cell, clock) in [(4096, 28_928), (8192, 57_856)] {
        assert_eq!(
            observed_pulses[positions.binary_search(&cell).unwrap()],
            clock
        );
    }
    assert_eq!(
        observed_bytes
            .iter()
            .map(|&(_, byte)| byte)
            .collect::<Vec<_>>(),
        payload
    );
    for gap in [56, 57] {
        assert!(observed_bytes
            .windows(2)
            .any(|pair| pair[1].0 - pair[0].0 == gap));
    }
    for (byte, clocks) in [(512, 28_928), (1024, 57_856)] {
        assert!((observed_bytes[byte].0 - observed_bytes[0].0).abs_diff(clocks) <= 1);
    }
    assert!(!m.memory_bus.paula.dma_active);
}

#[test]
fn synthesized_sector_byte_ready_crosses_the_expected_pal_and_ntsc_clocks() {
    use floppy_image::{prepare_tracks, PreparedTrack, FORMATTED_DISK_BYTES};

    let image = vec![0; FORMATTED_DISK_BYTES];
    for (standard, turn, cells, expected_bytes, first_byte, checkpoint) in [
        (
            VideoStandard::Pal,
            709_379,
            101_339,
            12_668,
            2096,
            [118_165, 118_221, 118_278, 118_334],
        ),
        (
            VideoStandard::Ntsc,
            715_909,
            102_272,
            12_784,
            2541,
            [143_085, 143_141, 143_198, 143_254],
        ),
    ] {
        let prepared = prepare_tracks(&image, standard).unwrap();
        let PreparedTrack::Sector { packed_bits } = prepared.into_iter().next().unwrap() else {
            panic!("Expected an encoded sector surface");
        };
        let mut tracks = vec![floppy::Track::silent(); 160];
        tracks[0] = floppy::Track::from_grid_cells(standard.color_clock_hz(), packed_bits).unwrap();
        assert_eq!(
            magnetic_storage_bytes(&tracks[0]),
            Some((expected_bytes, 0))
        );
        let mut m = mounted(
            standard,
            0,
            floppy::FloppyDisk::from_tracks(tracks).unwrap(),
        );
        assert!(!m.floppy.pins.index_high);
        assert!(m.memory_bus.paula.set_dsksync(0x4489));
        assert!(m.memory_bus.paula.set_adkcon(0x8500));
        let at = |byte: u64| ((byte * 8 - 1) * turn).div_ceil(cells) + 11;
        let index = m.cck;
        // Clear earlier sector syncs before the preamble of the selected sector.
        let preamble = (first_byte - 1) / 1088 * 1088;
        let preamble_cck = (preamble * 8 * turn).div_ceil(cells);
        m.step_cycles(preamble_cck);
        assert!(m.memory_bus.paula.set_intreq(0x1000));
        m.step_cycles(at(first_byte - 1) - preamble_cck);
        m.memory_bus.paula.read_dskbytr();
        assert_ne!(m.memory_bus.paula.intreqr() & 0x1000, 0);
        let observed = sample_byte_ready(&mut m, index + at(first_byte + 31));
        assert_eq!(
            observed,
            (first_byte..first_byte + 32)
                .map(|byte| (index + at(byte), 0xaa))
                .collect::<Vec<_>>(),
            "{standard:?}"
        );
        assert_eq!(
            observed[14..18]
                .iter()
                .map(|&(cck, _)| cck - index)
                .collect::<Vec<_>>(),
            checkpoint
        );
        assert!(!m.memory_bus.paula.dma_active);
    }
}

#[test]
fn aligned_fast_dma_writes_128_words_and_reads_them_back_before_collection() {
    const WORDS: u16 = 128;
    const PERIODS: u64 = 2048;
    const SYNC: u16 = 0x5125;
    for (standard, turn, cells, expected_bytes) in [
        (VideoStandard::Pal, 709_379_u64, 101_339, 12_668),
        (VideoStandard::Ntsc, 715_909_u64, 102_272, 12_784),
    ] {
        // The first reserved disk slot delivers its sample after 213 CCKs.
        // Set the starting angle so that sample overwrites the 31st cell.
        let first_angle = (31 * turn).div_ceil(cells);
        let drive_offset = (first_angle - 213) as u32;
        let mut data = vec![0; expected_bytes];
        pack_bytes(&mut data, 30 - 16, SYNC.to_be_bytes());
        let clock_hz = standard.color_clock_hz();
        let track = floppy::Track::from_grid_cells(clock_hz, data).unwrap();
        let mut tracks = vec![floppy::Track::silent(); 160];
        tracks[0] = track;
        let mut m = mounted(
            standard,
            0,
            floppy::FloppyDisk::from_tracks(tracks).unwrap(),
        );
        advance_drive_clock(&mut m, drive_offset);
        let index_cck = m.cck - u64::from(drive_offset);
        m.floppy.enable_floppy_recording_observer();
        for word in 0..u32::from(WORDS) {
            m.memory_bus
                .memory
                .write_chip_word_debug(0x2000 + 2 * word, 0xaaaa);
        }
        start_dma(&mut m, 0x2000, 0xc000 | WORDS, SYNC);
        let first = index_cck + first_angle;
        let mut pulses = Vec::new();
        let mut dma_complete = None;
        m.step_cycles(first - m.cck - 1);
        assert!(m.floppy.pins.write_enable_high);
        for offset in 0..PERIODS * 7 {
            m.step_cck();
            assert!(
                !m.floppy.pins.write_enable_high,
                "{standard:?}, sample {offset}"
            );
            if !m.floppy.pins.write_data_high {
                pulses.push(offset);
            }
            if !m.memory_bus.paula.dma_active && dma_complete.is_none() {
                assert_ne!(m.memory_bus.paula.intreqr() & 2, 0);
                dma_complete = Some(m.cck);
            }
        }
        m.step_cck();
        assert_eq!(m.cck - first, 14_336);
        assert!(m.floppy.pins.write_enable_high);
        assert_eq!(m.memory_bus.agnus.dskpt, 0x2100);
        assert!(dma_complete.unwrap() < m.cck);
        assert_eq!(pulses, (0..14_336).step_by(14).collect::<Vec<_>>());

        assert!(m.memory_bus.paula.set_dsklen(0)); // Return the separator to read mode.
        assert!(m.memory_bus.paula.set_intreq(0x1000));
        let next_index = index_cck + u64::from(clock_hz / 5);
        m.step_cycles(next_index - m.cck - 1);
        assert!(m.floppy.pins.index_high);
        m.step_cck();
        assert!(!m.floppy.pins.index_high);
        let sync_sample = next_index + (30 * turn).div_ceil(cells) + 4;
        m.step_cycles(sync_sample - m.cck);
        assert_ne!(m.memory_bus.paula.intreqr() & 0x1000, 0);
        m.memory_bus.paula.read_dskbytr();
        let observed = sample_byte_ready(&mut m, sync_sample + 256 * 56);
        assert_eq!(
            observed,
            (1..=256)
                .map(|byte| (sync_sample + byte * 56, 0xaa))
                .collect::<Vec<_>>(),
            "{standard:?}"
        );

        let closed = m.floppy.take_floppy_recordings().into_snapshots();
        assert_eq!(closed.len(), 1);
        assert_eq!(
            (closed[0].first_tick(), closed[0].count()),
            (first_angle as u32, 14_336)
        );
        assert!(!closed[0].normalized());
        assert!(closed[0].track().exceptional_positions().is_empty());
    }
}

#[test]
fn drive_index_latches_only_one_ciab_flag_request_per_revolution() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, common::nominal_disk());
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(3);
    assert_eq!(m.memory_bus.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.memory_bus.cia_a.icr() & 0x10, 0);
    let width = (standard.color_clock_hz() * 4).div_ceil(1000);
    m.step_cycles(u64::from(width - 4));
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(2);
    assert!(m.floppy.pins.index_high);
    assert!(m.memory_bus.cia_b.pins.flag_high);
    assert_eq!(m.memory_bus.cia_b.icr() & 0x10, 0);
    m.step_cycles(u64::from(standard.color_clock_hz() / 5 - width - 1));
    assert!(!m.floppy.pins.index_high);
    assert!(m.memory_bus.cia_b.pins.flag_high);
    m.step_cck();
    assert_eq!(m.memory_bus.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.memory_bus.cia_a.icr() & 0x10, 0);
}

fn compare_snapshot(m: &mut A500Machine, ticks: u32) {
    let encoded = serde_json::to_string(&m.save_state()).unwrap();
    let mut resumed = A500Machine::new(config::A500Config::default());
    resumed.load_state(&serde_json::from_str(&encoded).unwrap());
    for _ in 0..ticks {
        m.step_cck();
        resumed.step_cck();
        assert_eq!(m.floppy.pins, resumed.floppy.pins);
        assert_eq!(
            m.memory_bus.cia_a.pins.port_a_input,
            resumed.memory_bus.cia_a.pins.port_a_input
        );
        assert_eq!(m.floppy.drive(0).cylinder, resumed.floppy.drive(0).cylinder);
    }
    assert_eq!(m.save_state(), resumed.save_state());
}

#[test]
fn snapshots_preserve_transient_motion_head_activity_and_the_asserted_index() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, common::nominal_disk());
    compare_snapshot(&mut m, 14_200); // Resume inside the INDEX aperture.
    common::cia::write_byte(&mut m, 0xbfd100, 0xff);
    common::cia::write_byte(&mut m, 0xbfd100, 0xf7);
    m.step_cycles(3721);
    compare_snapshot(&mut m, 2000); // Coasting with flux still passing the head.
    common::cia::write_byte(&mut m, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut m, 0xbfd100, 0x75);
    m.step_cycles(1700);
    assert!(!m.floppy.drive(0).is_ready());
    compare_snapshot(&mut m, 42_000);
    assert!(m.floppy.drive(0).is_ready());
    common::cia::write_byte(&mut m, 0xbfd100, 0x74);
    m.step_cycles(10);
    common::cia::write_byte(&mut m, 0xbfd100, 0x75);
    m.step_cycles(397);
    compare_snapshot(&mut m, 10_641);
    assert_eq!(m.floppy.drive(0).cylinder, 1);
    compare_snapshot(&mut m, 53_204);
}

#[test]
fn cold_warm_and_guest_reset_cancel_seek_and_dma_and_retain_the_recording_and_angle() {
    let mut reference = common::continuation::rom_machine(&[0x4e70, 0x60fe]);
    reference.cpu.state.set_stopped(true);
    reference
        .floppy
        .drive_mut(0)
        .insert_disk(common::nominal_disk());
    reference.floppy.drive_mut(0).cylinder = 23;
    common::cia::configure_drive_control_outputs(&mut reference);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x75);
    reference.step_cycles(9_567);
    for addr in (0x2000..0x2100).step_by(2) {
        reference
            .memory_bus
            .memory
            .write_chip_word_debug(addr, 0xaaaa);
    }
    start_dma(&mut reference, 0x2000, 0xc080, 0x4489);
    reference.step_cycles(1_000);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x74);
    reference.step_cycles(10);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x75);
    reference.floppy.drive_mut(0).write_protected = true;

    // The drive advances before the CPU in each CCK. Keep the reference
    // running up to the same physical instant at which the guest asserts RESET.
    let mut guest = reference.clone();
    guest.cpu.state.set_stopped(false);
    for _ in 0..66 {
        reference.step_cck();
        guest.step_cck();
        if guest.cpu.state.is_reset_line_asserted() {
            break;
        }
    }
    assert!(guest.cpu.state.is_reset_line_asserted());
    assert!(reference.memory_bus.paula.dma_active && reference.memory_bus.agnus.dskpt > 0x2000);
    assert!(!reference.floppy.pins.write_enable_high);
    assert!(reference
        .floppy
        .pins
        .incoming
        .is_some_and(|input| !input.write_enable_high));

    let before = serde_json::to_value(&reference.floppy.drive(0)).unwrap();
    assert_ne!(before["spindle_speed"], 0);
    assert_eq!(before["head_travel"][0], 24);
    assert_eq!(before["cylinder"], 23);
    assert_eq!(before["disk_change_flip_flop"], false);
    assert_ne!(before["spindle_fraction"], 0);
    assert_ne!(before["cell_phase"], 0);
    assert!(before["track_data"][46]["Grid"]["exceptions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|byte| byte != 0));
    let mut cold = reference.clone();
    cold.reset();
    cold.cpu.state.set_stopped(true);
    reference.reset_warm();
    reference.cpu.state.set_stopped(true);
    for machine in [&mut cold, &mut reference, &mut guest] {
        let released = floppy::FloppyPins {
            incoming: Some(floppy::FloppyInputs {
                control: 0xff,
                write_data_high: true,
                write_enable_high: true,
            }),
            ..Default::default()
        };
        assert_eq!(machine.floppy.pins, released);
        for _ in 0..12_000 {
            machine.step_cck();
            assert_eq!(machine.floppy.pins, released);
            assert!(!machine.memory_bus.paula.dma_active);
            assert_eq!(machine.memory_bus.agnus.dskpt, 0);
            assert_eq!(machine.memory_bus.paula.interrupts.intreq & 0x1002, 0);
        }
        assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 0);
        let drive = &machine.floppy.drive(0);
        assert!(drive.connected && drive.disk_inserted && drive.write_protected);
        assert!(!drive.motor_on && !drive.selected && !drive.is_ready());
        let after = serde_json::to_value(drive).unwrap();
        assert!(
            before["track_data"] == after["track_data"],
            "reset changed the recorded medium"
        );
        for field in [
            "cylinder",
            "disk_change_flip_flop",
            "rotation_bit",
            "cell_phase",
            "spindle_fraction",
        ] {
            assert_eq!(before[field], after[field], "{field}");
        }
        assert_eq!(after["spindle_speed"], 0);
        assert!(after["head_travel"].is_null());
        assert_eq!(after["settle_cck"], 0);
        assert_eq!(after["read_recovery_cck"], 0);
    }
    assert_eq!(
        guest.cpu.state.instruction_pc(),
        common::continuation::BOOT_PC + 2
    );
}

#[test]
fn resetting_mid_seek_preserves_the_recording_and_fractional_angle_and_cancels_pending_work() {
    let mut controller = floppy::ScheduledFloppy::default();
    controller.drive_mut(0).insert_disk(common::nominal_disk());
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x7f,
        write_data_high: true,
        write_enable_high: true,
    });
    controller.step_cck();
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x75,
        write_data_high: false,
        write_enable_high: false,
    });
    for _ in 0..9_567 {
        controller.step_cck();
    }
    for control in [0x74, 0x75] {
        controller.capture_inputs(floppy::FloppyInputs {
            control,
            write_data_high: false,
            write_enable_high: false,
        });
        controller.step_cck();
    }
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x74,
        write_data_high: false,
        write_enable_high: false,
    });
    controller.drive_mut(0).write_protected = true;
    // Read the saved representation to observe fractional angle and recorded
    // media without adding debugger accessors to the drive's execution path.
    let before = serde_json::to_value(&controller.drive(0)).unwrap();
    assert!(before["head_travel"].is_array());
    assert_ne!(before["spindle_fraction"], 0);
    assert_ne!(before["cell_phase"], 0);
    assert!(before["track_data"][0]["Grid"]["exceptions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|byte| byte != 0));
    controller.reset();
    for _ in 0..12_000 {
        controller.sample_input_pins();
        controller.step_cck();
    }
    let drive = &controller.drive(0);
    let after = serde_json::to_value(drive).unwrap();
    assert!(drive.connected && drive.disk_inserted && drive.write_protected);
    for field in [
        "track_data",
        "cylinder",
        "disk_change_flip_flop",
        "spindle_fraction",
        "cell_phase",
        "rotation_bit",
    ] {
        assert_eq!(before[field], after[field], "{field}");
    }
    assert!(!drive.motor_on && !drive.selected && !drive.is_ready());
    assert_eq!(after["spindle_speed"], 0);
    assert!(after["head_travel"].is_null());
    assert_eq!(after["settle_cck"], 0);
    assert_eq!(after["read_recovery_cck"], 0);
    assert_eq!(controller.pins, floppy::FloppyPins::default());
}

#[test]
fn full_snapshots_keep_all_track_wire_tags_and_resume_the_exact_pulses_and_dma() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let bytes = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    for (declared, written) in [
        (0, false),
        (0, true),
        (100_000, false),
        (100_006, false),
        (100_006, true),
    ] {
        let track = match declared {
            0 => common::sector_track(standard, bytes),
            100_000 => floppy::Track::from_packed_revolution(declared, bytes.to_vec()).unwrap(),
            _ => {
                let mut packed = bytes.to_vec();
                packed.push(0xb3); // Six data bits and two low padding bits.
                floppy::Track::from_packed_revolution(declared, packed).unwrap()
            }
        };
        let mut tracks = vec![floppy::Track::silent(); 160];
        tracks[0] = track;
        let mut original = mounted(
            standard,
            0,
            floppy::FloppyDisk::from_tracks(tracks).unwrap(),
        );
        if written {
            assert!(!original.floppy.pins.index_high);
            assert!(!original.floppy.tracks(0).as_ref().unwrap()[0].pulse_at(2, hz));
            // Advance from INDEX with the motherboard parked. Deliver the
            // connector capture before stepping each drive clock.
            original.floppy.step_cck();
            for gate_open in [true, false] {
                original.floppy.capture_inputs(floppy::FloppyInputs {
                    control: 0x77,
                    write_enable_high: !gate_open,
                    write_data_high: !gate_open,
                });
                original.floppy.step_cck();
                assert_eq!(original.floppy.pins.write_enable_high, !gate_open);
            }
            original.floppy.rebase_cck(original.cck);
            // The new transition is at tick 2, before the first nominal cell boundary.
            assert!(original.floppy.tracks(0).as_ref().unwrap()[0].pulse_at(2, hz));
            align_to_index(&mut original, standard);
        }

        let tracks = original.floppy.tracks(0).as_ref().unwrap();
        assert_eq!(serde_json::to_value(&tracks[1]).unwrap(), "Silent");
        let wire = serde_json::to_value(&tracks[0]).unwrap();
        if declared != 0 && !written {
            let raw = &wire["Uniform"];
            assert_eq!(raw["bits"], declared);
            assert_eq!(raw["data"][0], 0xaa);
            if declared == 100_006 {
                assert_eq!(raw["data"][12_500], 0xb3);
            }
        } else {
            let grid = &wire["Grid"];
            assert_eq!(grid["clock_hz"], hz);
            assert_eq!(grid["data"][0], 0xaa);
            assert_eq!(grid["data"].as_array().unwrap().len(), 12_668);
            if written {
                assert_eq!(grid["exceptions"][0], 0x40);
            } else {
                assert!(grid["exceptions"].is_null());
            }
            if declared == 100_006 {
                assert_eq!(grid["data"][12_500], 0xb2);
            }
        }

        // The second sync ends at bit 64 and DMA counts that as word one.
        // Match the Agnus phase of word 12 for the received 13-word sequence.
        original.memory_bus.agnus.hpos = if declared == 0 || written {
            sector_dma_phase(standard, 120, 64 + 11 * 16)
        } else {
            120
        };
        start_dma(&mut original, 0x2000, 0x8000 | 13, 0x4489);
        for _ in 0..1_200 {
            original.step_cck();
            if original.memory_bus.agnus.dskpt == 0x2006 {
                break;
            }
        }
        assert_eq!(
            original.memory_bus.agnus.dskpt, 0x2006,
            "{declared} raw bits, written={written}"
        );
        assert!(original.memory_bus.paula.dma_active);
        let mut receiving = A500Machine::new(config::A500Config::default());
        let serialized = serde_json::to_vec(&original.save_state()).unwrap();
        receiving.load_owned_state(serde_json::from_slice(&serialized).unwrap());
        assert_eq!(original.save_state(), receiving.save_state());

        let transfers = complete(&mut original);
        assert_eq!(transfers.len(), 10);
        assert_eq!(transfers, complete(&mut receiving));
        assert_eq!(original.save_state(), receiving.save_state());
        let mut seen_index = false;
        for _ in 0..=hz / 5 {
            let released = original.floppy.pins.index_high;
            original.floppy.step_cck();
            receiving.floppy.step_cck();
            assert_eq!(original.floppy.pins, receiving.floppy.pins);
            if released && !original.floppy.pins.index_high {
                seen_index = true;
                break;
            }
        }
        assert!(seen_index, "{declared} raw bits, written={written}");
    }
}
