//! Autonomous ADF transitions through Paula, DMAL, Agnus and Chip RAM.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "floppy_media_dma/connector_delivery.rs"]
mod connector_delivery;
#[path = "floppy_media_dma/manual_progress.rs"]
mod manual_progress;
use common::MachineHarness;
use config::{custom_reg, A500Preset, VideoStandard};
use machine_loop::{A500Machine, A500State};

fn mounted(standard: VideoStandard, side: u8, adf: &[u8]) -> A500Machine {
    let mut harness = MachineHarness::new_with_preset(A500Preset::Standard1Mb);
    if standard == VideoStandard::Ntsc {
        harness.machine = A500Machine::new(config::A500Config::standard_1mb(standard));
        harness.machine.physical_memory.map_chip_ram_to_low_memory();
    }
    // CPU contends for Chip RAM while incrementing D0.
    harness.load_cpu_code(0x10000, &[0x7000, 0x5280, 0x60fc]);
    let m = &mut harness.machine;
    assert!(m.floppy.drive_mut(0).insert_disk(adf));
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, if side == 0 { 0x77 } else { 0x73 });
    m.step_cycles(2);
    // Prepare a steady drive aligned to sector zero before timing the RAM transfer.
    advance_drive_clock(m, standard.color_clock_hz().div_ceil(2));
    assert!(m.floppy.drive(0).is_ready());
    align_to_index(m, standard);
    harness.machine
}

// Move the drive while keeping the motherboard and its pending capture parked.
fn advance_drive_clock(m: &mut A500Machine, ticks: u32) {
    for tick in 1..=ticks {
        m.floppy.step_at(m.cck.wrapping_add(u64::from(tick)));
    }
    m.floppy.rebase_cck(m.cck);
}

fn align_to_index(m: &mut A500Machine, standard: VideoStandard) {
    let mut ticks = 0u32;
    loop {
        let released = m.floppy.pins.index_high;
        ticks += 1;
        m.floppy.step_at(m.cck.wrapping_add(u64::from(ticks)));
        if released && !m.floppy.pins.index_high {
            break;
        }
        assert!(ticks <= standard.color_clock_hz() / 5);
    }
    m.floppy.rebase_cck(m.cck);
}

fn start_dma(m: &mut A500Machine, address: u16, length: u16, sync: u16) {
    assert!(m
        .memory_bus()
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTL, address, "DMA"));
    assert!(m.paula.set_dsksync(sync));
    assert!(m.paula.set_adkcon(0x8500));
    assert!(m
        .memory_bus()
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8210, "DMA"));
    assert!(m.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(!m.paula.dma_active);
    assert!(m.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(m.paula.dma_active);
    assert_ne!(m.paula.peek_dskbytr() & 0x4000, 0);
}

fn reading(standard: VideoStandard, side: u8, words: u16) -> A500Machine {
    let mut machine = mounted(standard, side, &vec![0; floppy::FORMATTED_DISK_BYTES]);
    // Keep an earlier word queued at the end of the header and wrap reads.
    machine.agnus.hpos = 120;
    start_dma(&mut machine, 0x2000, 0x8000 | words, 0x4489);
    machine
}

#[test]
fn final_header_word_depends_on_pending_disk_words() {
    let ready = mounted(
        VideoStandard::Pal,
        1,
        &vec![0; floppy::FORMATTED_DISK_BYTES],
    );
    for (phase, pending, expected_pointer) in [(0, 1, 0x2008), (140, 0, 0x2006)] {
        let mut m = ready.clone();
        m.agnus.hpos = phase;
        for address in (0x2000..=0x2008).step_by(2) {
            m.physical_memory.write_chip_word_debug(address, 0xdead);
        }
        start_dma(&mut m, 0x2000, 0x8004, 0x4489);
        // The final header byte changes from $55 to $29 regardless of DMA admission.
        let mut saw_final_byte = false;
        let mut completions = 0;
        for _ in 0..1_200 {
            let prior_byte = m.paula.peek_dskbytr() as u8;
            let prior_words = m.paula.disk.buffered_words();
            let prior_pointer = m.agnus.dskpt;
            let block_set = m.paula.intreqr() & 2 != 0;
            m.step_cck();
            if prior_byte == 0x55 && m.paula.peek_dskbytr() as u8 == 0x29 {
                assert!(!saw_final_byte);
                saw_final_byte = true;
                assert_eq!(prior_words, pending);
                assert_eq!(prior_pointer, 0x2006 - 2 * pending as u32);
                assert_eq!(m.agnus.dskpt, prior_pointer, "no concurrent RAM grant");
                assert_eq!(
                    m.paula.disk.buffered_words(),
                    if pending == 0 { 0 } else { 2 }
                );
                assert_eq!(m.paula.intreqr() & 2 != 0, pending == 0);
            }
            if !block_set && m.paula.intreqr() & 2 != 0 {
                completions += 1;
                assert!(saw_final_byte);
                assert_eq!(m.agnus.dskpt, expected_pointer);
                assert!(m.paula.set_intreq(2));
            }
        }
        assert!(saw_final_byte);
        assert_eq!(completions, 1);
        assert!(!m.paula.dma_active);
        assert_eq!(m.agnus.dskpt, expected_pointer);
        assert_eq!(m.paula.intreqr() & 2, 0);
        let words = [0x2000, 0x2002, 0x2004, 0x2006, 0x2008]
            .map(|address| m.physical_memory.read_chip_word_debug(address));
        let final_word = if pending == 0 { 0xdead } else { 0x5529 };
        assert_eq!(words, [0x4489, 0x552a, 0xaaa5, final_word, 0xdead]);
    }
}

fn complete(machine: &mut A500Machine) -> Vec<(u64, u16)> {
    let mut transfers = Vec::new();
    let mut pointer = machine.agnus.dskpt;
    for _ in 0..800_000 {
        machine.step_cck();
        if machine.agnus.dskpt != pointer {
            assert_eq!(machine.agnus.dskpt, pointer + 2);
            transfers.push((
                machine.cck,
                machine.physical_memory.read_chip_word_debug(pointer),
            ));
            pointer += 2;
        }
        if !machine.paula.dma_active {
            return transfers;
        }
    }
    panic!("autonomous DMA timed out");
}

// Give the sector a nonzero label and independently repair its header checksum.
fn labeled_sector(number: u8, data: &[u8; 512]) -> Vec<u8> {
    let mut raw = floppy::encode_amiga_sector(0, number, data);
    raw[19] ^= 1;
    raw[55] ^= 1;
    let mut previous = raw[7];
    for byte in &mut raw[8..] {
        let data = *byte & 0x55;
        *byte = data | (!(data << 1 | data >> 1 | previous << 7) & 0xaa);
        previous = *byte;
    }
    raw
}

fn write_sector(m: &mut A500Machine, raw: &[u8]) {
    for (i, bytes) in raw.chunks_exact(2).enumerate() {
        m.physical_memory.write_chip_word_debug(
            0x2000 + 2 * i as u32,
            u16::from_be_bytes([bytes[0], bytes[1]]),
        );
    }
    start_dma(m, 0x2000, 0xc000 | (raw.len() as u16 / 2), 0x4489);
}

fn finish_sector(m: &mut A500Machine) {
    complete(m);
    assert!(
        !m.floppy.pins.write_enable_high,
        "FIFO is still draining after DMA completion"
    );
    assert!(m.floppy.take_floppy_recordings().is_empty());
    for _ in 0..1_000 {
        m.step_cck();
        if m.floppy.pins.write_enable_high {
            return;
        }
    }
    panic!("write gate did not close");
}

#[test]
fn protected_dma_preserves_raw_media_and_writable_dma_publishes_the_final_labeled_sector_once() {
    let adf = vec![0; floppy::FORMATTED_DISK_BYTES];
    let mut data = [0xa5; 512];
    data[510..].copy_from_slice(&[0x16, 0xf3]);
    let raw = labeled_sector(0, &data);
    let mut m = mounted(VideoStandard::Pal, 0, &adf);
    m.floppy.enable_floppy_recording_observer();
    let mut protected = m.clone();
    protected.floppy.drive_mut(0).write_protected = true;
    let drive = protected.floppy.drive(0);
    assert!(drive.selected && drive.is_ready());
    write_sector(&mut protected, &raw);
    assert_eq!(protected.cia_a.pins.port_a_input & 8, 0);
    finish_sector(&mut protected);
    assert_eq!(protected.agnus.dskpt, 0x2000 + raw.len() as u32);
    assert_ne!(protected.paula.intreqr() & 2, 0);
    assert!(protected.floppy.take_floppy_recordings().is_empty());
    assert_eq!(protected.floppy.tracks(0), m.floppy.tracks(0));

    write_sector(&mut m, &raw);
    assert_eq!(m.cia_a.pins.port_a_input & 8, 8);
    m.step_cycles(28_000);
    assert!(m.paula.dma_active && !m.floppy.pins.write_enable_high);
    let mut resumed = A500Machine::new(config::A500Config::default());
    resumed.floppy.enable_floppy_recording_observer();
    resumed.load_owned_state(m.save_state());
    resumed
        .floppy
        .restore_floppy_recording_progress(m.floppy.floppy_recording_progress());
    assert!(resumed.floppy.take_floppy_recordings().is_empty());
    finish_sector(&mut m);
    finish_sector(&mut resumed);
    let after_write = m.save_state();
    assert_eq!(after_write, resumed.save_state());
    // The receiving observer already has a completed write waiting for collection.
    let mut stale = resumed.clone();
    stale.load_state(&after_write);
    assert!(stale.floppy.take_floppy_recordings().is_empty());
    let expected = [floppy::RecordedSector {
        track: 0,
        sector: 0,
        data,
    }];
    for machine in [&mut m, &mut resumed] {
        let results = machine.floppy.take_floppy_recordings();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].drive, 0);
        assert_eq!(results[0].sectors, expected);
        assert!(machine.floppy.take_floppy_recordings().is_empty());
    }
    resumed.load_owned_state(after_write);
    resumed.step_cycles(30);
    assert!(
        resumed.floppy.take_floppy_recordings().is_empty(),
        "restoring does not replay a completed write"
    );
}

#[test]
fn circular_recordings_validate_labels_checksums_and_unique_sector_numbers() {
    let standard = VideoStandard::Ntsc;
    let mut start = mounted(standard, 0, &vec![0; floppy::FORMATTED_DISK_BYTES]);
    start.floppy.enable_floppy_recording_observer();
    // Write through INDEX from the gap into sector zero.
    advance_drive_clock(&mut start, standard.color_clock_hz() / 5 - 800);
    for (number, payload, corrupt, valid) in [
        (0, 0x59, false, true),
        (0, 0, false, true),
        (0, 0x73, true, false),
        (1, 0x84, false, false),
    ] {
        let mut m = start.clone();
        let mut raw = labeled_sector(number, &[payload; 512]);
        if corrupt {
            raw[63] ^= 1;
        }
        write_sector(&mut m, &raw);
        finish_sector(&mut m);
        let records = m.floppy.take_floppy_recordings();
        assert_eq!(records.len(), 1);
        let record = &records[0];
        if valid && payload != 0 {
            assert_eq!(
                record.sectors,
                [floppy::RecordedSector {
                    track: 0,
                    sector: 0,
                    data: [payload; 512]
                }]
            );
        } else {
            assert!(
                record.sectors.is_empty(),
                "label-only, corrupt or duplicate recording must retain the ADF"
            );
        }
    }
}

#[test]
fn a_quick_slot_inside_the_trailing_gap_keeps_only_sectors_from_the_still_open_gate() {
    let mut m = mounted(
        VideoStandard::Pal,
        0,
        &vec![0; floppy::FORMATTED_DISK_BYTES],
    );
    m.floppy.enable_floppy_recording_observer();
    // Move logical sector zero away from INDEX and destroy three other headers.
    let mut raw = vec![0x92; 3 * 1088];
    raw.extend(labeled_sector(0, &[0x93; 512]));
    // The remaining write after the quick slot contains no sector header.
    raw.extend_from_slice(&[0x92; 512]);
    write_sector(&mut m, &raw);
    // Sixteen words into the tail, even the three-word FIFO has emitted the sector.
    while m.agnus.dskpt < 0x2000 + 4 * 1088 + 32 {
        m.step_cck();
        assert!(m.paula.dma_active);
    }
    assert!(!m.floppy.pins.write_enable_high);
    let quick = m.save_state();
    let progress = m.floppy.floppy_recording_progress();
    finish_sector(&mut m);
    let written = m.floppy.take_floppy_recordings();
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0].sectors,
        [floppy::RecordedSector {
            track: 0,
            sector: 0,
            data: [0x93; 512]
        }]
    );
    let completed = m.save_state();

    m.load_owned_state(quick);
    m.floppy.restore_floppy_recording_progress(progress);
    assert!(m.floppy.take_floppy_recordings().is_empty());
    finish_sector(&mut m);
    assert_eq!(m.save_state(), completed);
    assert_eq!(m.floppy.take_floppy_recordings(), written);
}

#[test]
fn image_alone_supplies_exact_words_on_both_surfaces_and_video_clocks() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        for side in [0, 1] {
            let mut m = reading(standard, side, 13);
            let transfers = complete(&mut m);
            let actual: Vec<_> = transfers.iter().map(|(_, word)| *word).collect();
            // FF track 00 0B, split odd/even; clocks carried from sync 4489.
            let even_track = if side == 0 { 0xaaa9 } else { 0x2aa9 };
            let expected = [
                0x4489,
                0x552a,
                0xaaa5,
                if side == 0 { 0x552a } else { 0x5529 },
                even_track,
                0x2aaa,
                0xaaaa,
                0xaaaa,
                0xaaaa,
                0xaaaa,
                0xaaaa,
                0xaaaa,
                0xaaaa,
            ];
            assert_eq!(actual, expected);
            assert_eq!(m.floppy.drive(0).side, side);
            assert_eq!(m.agnus.dskpt, 0x201a);
            assert_eq!(m.paula.disk_activity.sequences[0], 14);
            assert!(m.paula.disk_activity.sequences[1..]
                .iter()
                .all(|sequence| *sequence == 0));
            assert_eq!(m.physical_memory.read_chip_word_debug(0x201a), 0);
            assert_eq!(m.paula.dsklen & 0x3fff, 0);
            assert_eq!(m.paula.interrupts.intreq & 0x1002, 0x1002);
            assert!(m.cpu.state.d_long(0) > 0);
            assert_ne!(m.paula.peek_dskbytr() & 0x8000, 0);
            m.paula.read_dskbytr();
            assert_eq!(m.paula.peek_dskbytr() & 0x8000, 0);
            let pointer = m.agnus.dskpt;
            m.step_cycles(1000);
            assert_eq!(m.agnus.dskpt, pointer, "completion cannot replay a word");
        }
    }
}

#[test]
fn serialized_mid_transfer_resumes_media_and_exact_completion_cck() {
    let mut m = reading(VideoStandard::Pal, 0, 24);
    while m.agnus.dskpt < 0x2006 {
        m.step_cck();
    }
    m.step_cycles(19); // Partial cell/word and pending connector state.
    let encoded = serde_json::to_string(&m.save_state()).unwrap();
    let state: A500State = serde_json::from_str(&encoded).unwrap();
    let mut restored = A500Machine::new(config::A500Config::default());
    restored.load_state(&state);
    let original_words = complete(&mut m);
    assert_eq!(complete(&mut restored), original_words);
    assert_eq!(m.save_state(), restored.save_state());
    assert!(restored.floppy.drive(0).disk_inserted);
}

#[test]
fn chip_ram_write_pulses_survive_serialization_and_read_back_at_their_recorded_spacing() {
    let words = [
        0xaaaa, 0x5224, 0x9254, 0xaa49, 0x24a9, 0x2a52, 0x492a, 0x9292,
    ];
    let mut machine = mounted(
        VideoStandard::Pal,
        0,
        &vec![0; floppy::FORMATTED_DISK_BYTES],
    );
    for (i, word) in words.into_iter().enumerate() {
        machine
            .physical_memory
            .write_chip_word_debug(0x2000 + 2 * i as u32, word);
    }
    start_dma(&mut machine, 0x2000, 0xc008, 0x5224);
    for _ in 0..1000 {
        machine.step_cck();
        if machine.paula.pins.disk_write_enable {
            break;
        }
    }
    assert!(machine.paula.pins.disk_write_enable && machine.floppy.pins.write_enable_high);
    let json = serde_json::to_string(&machine.save_state()).unwrap();
    let mut restored = A500Machine::new(config::A500Config::default());
    restored.load_state(&serde_json::from_str(&json).unwrap());
    let mut gate_open_ticks = 0;
    for _ in 0..2000 {
        machine.step_cck();
        restored.step_cck();
        assert_eq!(machine.floppy.pins, restored.floppy.pins);
        assert_eq!(machine.agnus.dskpt, restored.agnus.dskpt);
        assert_eq!(machine.paula.dma_active, restored.paula.dma_active);
        gate_open_ticks += usize::from(!machine.floppy.pins.write_enable_high);
    }
    assert_eq!(gate_open_ticks, words.len() * 16 * 7);
    assert_eq!(machine.agnus.dskpt, 0x2010);
    assert_eq!(machine.paula.dsklen & 0x3fff, 0);
    assert_eq!(machine.paula.interrupts.intreq & 2, 2);
    assert_eq!(machine.save_state(), restored.save_state());
    assert!(restored.paula.set_intreq(0x1002));
    restored.step_cycles(3);
    assert_eq!(restored.paula.interrupts.intreq & 0x1002, 0);
    // Start at sector zero again. Only the guest write contains the C2 sync.
    align_to_index(&mut restored, VideoStandard::Pal);
    restored
        .physical_memory
        .write_chip_word_debug(0x400c, 0xdead);
    assert_eq!(restored.paula.interrupts.intreq & 2, 0);
    start_dma(&mut restored, 0x4000, 0x8006, 0x5224);
    let returned: Vec<_> = complete(&mut restored)
        .into_iter()
        .map(|(_, word)| word)
        .collect();
    assert_eq!(returned, words[2..]);
    assert_eq!(restored.agnus.dskpt, 0x400c);
    assert_eq!(
        restored.physical_memory.read_chip_word_debug(0x400c),
        0xdead
    );
    assert_eq!(restored.paula.dsklen & 0x3fff, 0);
    assert_eq!(restored.paula.interrupts.intreq & 0x1002, 0x1002);
}

#[test]
fn raw_dma_crosses_track_gap_and_wrap_without_restarting_the_spindle() {
    let mut m = reading(VideoStandard::Pal, 0, 6263);
    while m.agnus.dskpt < 0x2004 {
        m.step_cck();
    }
    // Keep the acquired alignment, then retain subsequent sync words as raw data.
    assert!(m.paula.set_adkcon(0x0400));
    complete(&mut m);
    assert_eq!(m.physical_memory.read_chip_word_debug(0x2000), 0x4489);
    let word = |i: u32| m.physical_memory.read_chip_word_debug(0x2002 + i * 2);
    assert_eq!(
        (word(0), word(1), word(2), word(3)),
        (0x552a, 0xaaa5, 0x552a, 0xaaa9)
    );
    for i in 5980..6248 {
        assert_eq!(word(i), 0xaaaa);
    }
    assert_eq!((word(6248), word(6249)), (0x4489, 0x4489));
    for i in 0..12 {
        assert_eq!(word(6250 + i), word(i));
    }
    assert_eq!(m.agnus.dskpt, 0x2000 + 6263 * 2);
}

#[test]
fn reset_cancels_active_dma_but_preserves_media_without_false_completion() {
    let mut m = reading(VideoStandard::Pal, 0, 24);
    while m.agnus.dskpt < 0x2006 {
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
        assert_eq!(machine.agnus.dskpt, 0);
        assert!(!machine.paula.dma_active);
        assert_eq!(machine.paula.disk.buffered_words(), 0);
        assert_eq!(machine.paula.interrupts.intreq & 0x1002, 0);
        assert!(machine.floppy.pins.write_enable_high && machine.floppy.pins.index_high);
    }
    assert_eq!(cold.floppy, m.floppy);
}

#[test]
fn seek_reverse_and_side_selection_return_the_recorded_sector_on_each_surface() {
    let standard = VideoStandard::Pal;
    let mut adf = vec![0; floppy::FORMATTED_DISK_BYTES];
    for (i, track) in adf.chunks_exact_mut(11 * 512).enumerate() {
        track[..512].fill(i as u8);
    }
    let mut m = mounted(standard, 0, &adf);
    common::cia::write_byte(&mut m, 0xbfd100, 0x75);
    for cylinder in 1..=4 {
        m.step_cycles(10);
        common::cia::write_byte(&mut m, 0xbfd100, 0x74);
        m.step_cycles(10);
        common::cia::write_byte(&mut m, 0xbfd100, 0x75);
        m.step_cycles(10_643);
        assert_eq!(m.floppy.drive(0).cylinder, cylinder);
        assert!(m.floppy.drive(0).is_ready());
    }
    m.step_cycles(53_204);
    common::cia::write_byte(&mut m, 0xbfd100, 0x77);
    m.step_cycles(10);
    common::cia::write_byte(&mut m, 0xbfd100, 0x76);
    m.step_cycles(10);
    common::cia::write_byte(&mut m, 0xbfd100, 0x77);
    m.step_cycles(63_847); // 3 ms travel and 15 ms settling.
    assert_eq!(m.floppy.drive(0).cylinder, 3);
    for track in [6, 6, 7] {
        if track == 7 {
            common::cia::write_byte(&mut m, 0xbfd100, 0x73);
            m.step_cycles(356);
        }
        align_to_index(&mut m, standard);
        // The sector decoder needs the final word of each selected surface.
        m.agnus.hpos = 120;
        start_dma(&mut m, 0x2000, 0x8000 | 541, 0x4489);
        let mut sector = vec![0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89];
        for (_, word) in complete(&mut m) {
            sector.extend(word.to_be_bytes());
        }
        assert_eq!(sector.len(), 1088);
        assert_eq!(
            floppy::decode_amiga_sector(&sector),
            Ok((track, 0, [track; 512]))
        );
    }
}

#[test]
fn cia_step_during_a_read_silences_pulses_until_the_new_cylinder_settles() {
    const TRACK_BITS: u64 = 100_000;
    const TRACK_BYTES: u32 = TRACK_BITS as u32 / 8;
    const HEAD_ARRIVAL: u64 = 10_641;
    const READ_ELIGIBLE: u64 = HEAD_ARRIVAL + 53_204;
    const CLEAR_SYNC: u64 = 16 * 8 + 1;
    const SYNC_REQUEST: u16 = 0x1000;
    const CIAB_PRB: u32 = config::cia_reg::cia_b::REGISTER_PRB;

    // Three raw track descriptors. The unselected side of cylinder 0 is empty.
    let mut adf = b"UAE-1ADF\0\0\0\x03".to_vec();
    for bytes in [TRACK_BYTES, 0, TRACK_BYTES] {
        adf.extend([0, 0, 0, 1]);
        adf.extend(bytes.to_be_bytes());
        adf.extend((8 * bytes).to_be_bytes());
    }
    adf.resize(adf.len() + TRACK_BYTES as usize, 0xff);
    adf.resize(adf.len() + TRACK_BYTES as usize, 0x88);

    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, &adf);
    assert!(!m.floppy.pins.index_high);
    let index_cck = m.cck;
    let turn_cck = u64::from(standard.color_clock_hz() / 5);
    let boundary = |bit: u64| ((bit + 1) * turn_cck).div_ceil(TRACK_BITS);
    assert!(m.paula.set_adkcon(0x8100));
    assert!(m.paula.set_dsksync(0x0001));

    m.step_cycles(boundary(0));
    assert!(!m.floppy.pins.read_data_high);
    assert!(m.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.floppy.pins.read_data_high);
    assert!(!m.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.paula.pins.disk_read_high);
    m.step_cycles(index_cck + boundary(17) + 4 - m.cck);
    assert_eq!(m.paula.read_dskbytr() & 0x80ff, 0x80ff);
    assert_eq!(m.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);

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
            m.cia_a.pins.port_a_input & 0x20,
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
            m.paula.pins.disk_read_high, paula_pin_high,
            "Paula at travel tick {tick}"
        );
        assert_eq!(
            m.paula.peek_dskbytr() & 0x1000 != 0,
            (first_pulse + 4..first_pulse + 11).contains(&angle),
            "WORDEQUAL at travel tick {tick}"
        );
        if tick == CLEAR_SYNC {
            assert_eq!(m.paula.peek_dskbytr() & 0x80ff, 0x8000);
            assert_eq!(m.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);
            assert!(m.paula.set_intreq(SYNC_REQUEST));
        }
        if tick > CLEAR_SYNC {
            assert_eq!(
                m.paula.intreqr() & SYNC_REQUEST != 0,
                angle >= first_pulse + 4,
                "DSKSYN at travel tick {tick}"
            );
        }
    }
    assert!(!m.paula.dma_active);
}

#[test]
fn drive_index_latches_only_one_ciab_flag_request_per_revolution() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, &vec![0; floppy::FORMATTED_DISK_BYTES]);
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(3);
    assert_eq!(m.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.cia_a.icr() & 0x10, 0);
    let width = (standard.color_clock_hz() * 4).div_ceil(1000);
    m.step_cycles(u64::from(width - 4));
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(2);
    assert!(m.floppy.pins.index_high);
    assert!(m.cia_b.pins.flag_high);
    assert_eq!(m.cia_b.icr() & 0x10, 0);
    m.step_cycles(u64::from(standard.color_clock_hz() / 5 - width - 1));
    assert!(!m.floppy.pins.index_high);
    assert!(m.cia_b.pins.flag_high);
    m.step_cck();
    assert_eq!(m.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.cia_a.icr() & 0x10, 0);
}

fn compare_snapshot(m: &mut A500Machine, ticks: u32) {
    let encoded = serde_json::to_string(&m.save_state()).unwrap();
    let mut resumed = A500Machine::new(config::A500Config::default());
    resumed.load_state(&serde_json::from_str(&encoded).unwrap());
    for _ in 0..ticks {
        m.step_cck();
        resumed.step_cck();
        assert_eq!(m.floppy.pins, resumed.floppy.pins);
        assert_eq!(m.cia_a.pins.port_a_input, resumed.cia_a.pins.port_a_input);
        assert_eq!(m.floppy.drive(0).cylinder, resumed.floppy.drive(0).cylinder);
    }
    assert_eq!(m.save_state(), resumed.save_state());
}

#[test]
fn snapshots_preserve_transient_motion_head_activity_and_the_asserted_index() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, &vec![0; floppy::FORMATTED_DISK_BYTES]);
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
    assert!(reference
        .floppy
        .drive_mut(0)
        .insert_disk(&vec![0; floppy::FORMATTED_DISK_BYTES]));
    reference.floppy.drive_mut(0).cylinder = 23;
    common::cia::configure_drive_control_outputs(&mut reference);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x75);
    reference.step_cycles(9_567);
    for addr in (0x2000..0x2100).step_by(2) {
        reference
            .physical_memory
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
    assert!(reference.paula.dma_active && reference.agnus.dskpt > 0x2000);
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
    assert!(before["track_data"][46]["Recorded"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block.get("Recorded").is_some()));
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
            assert!(!machine.paula.dma_active);
            assert_eq!(machine.agnus.dskpt, 0);
            assert_eq!(machine.paula.interrupts.intreq & 0x1002, 0);
        }
        assert_eq!(machine.paula.disk.buffered_words(), 0);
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
    assert!(controller
        .drive_mut(0)
        .insert_disk(&vec![0; floppy::FORMATTED_DISK_BYTES]));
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
    assert!(before["track_data"][0]["Recorded"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block.get("Recorded").is_some()));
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
