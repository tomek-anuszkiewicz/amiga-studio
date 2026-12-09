//! Disk image transitions through Paula, DMAL, Agnus and Chip RAM.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../machine_loop/tests/common/mod.rs"]
mod common;
#[path = "disk_image/dma_fixture.rs"]
mod dma_fixture;
#[path = "../../machine_loop/tests/floppy_media_dma/fixture.rs"]
mod fixture;
#[path = "support/recording.rs"]
mod recording;

use config::VideoStandard;
use dma_fixture::{labeled_sector, mounted, reading};
use fixture::{
    advance_drive_clock, align_to_index, complete, finish_sector, start_dma, write_sector,
};
use machine_loop::{A500Machine, A500State};
use recording::{FloppyRecording, RecordedSector, RecordingFormat};
use save_state::disk_image::{mfm::decode_amiga_sector, DiskImageFormat, FORMATTED_DISK_BYTES};

fn take_changes(controller: &mut machine_loop::floppy::ScheduledFloppy) -> Vec<FloppyRecording> {
    let format = RecordingFormat::from_bytes(&vec![0; FORMATTED_DISK_BYTES]).unwrap();
    controller
        .take_floppy_recordings()
        .map(|gate| format.interpret(gate))
}

#[test]
fn protected_dma_preserves_raw_media_and_writable_dma_publishes_the_final_labeled_sector_once() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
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
    let receiving_storage = resumed.floppy.recording_storage().unwrap();
    resumed.load_owned_state(m.save_state());
    assert_eq!(resumed.floppy.recording_storage(), Some(receiving_storage));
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
    assert_eq!(stale.floppy.recording_storage(), Some(receiving_storage));
    assert!(stale.floppy.take_floppy_recordings().is_empty());
    let expected = [RecordedSector {
        track: 0,
        sector: 0,
        data,
    }];
    for machine in [&mut m, &mut resumed] {
        let results = take_changes(&mut machine.floppy);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].drive, 0);
        assert_eq!(results[0].sectors, expected);
        let mut updated = adf.clone();
        results[0].apply_to(&mut updated).unwrap();
        assert_eq!(&updated[..512], &data);
        assert_eq!(&updated[512..], &adf[512..]);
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
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    adf[11 * 512..12 * 512].fill(0x71);
    let format = DiskImageFormat::from_bytes(&adf).unwrap();
    let recording_format = RecordingFormat::from_bytes(&adf).unwrap();
    let mut start = mounted(standard, 0, &adf);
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
        let closed = m.floppy.take_floppy_recordings();
        let snapshots = closed.clone().into_snapshots();
        let records = closed.map(|gate| recording_format.interpret(gate));
        assert_eq!(records.len(), 1);
        let record = &records[0];
        if valid && payload != 0 {
            assert_eq!(
                record.sectors,
                [RecordedSector {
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
        assert_eq!(snapshots.len(), 1);
        let snapshot = &snapshots[0];
        assert_eq!((snapshot.drive(), snapshot.surface()), (0, 0));
        let mut current = adf.clone();
        format
            .apply_track_snapshot(
                &mut current,
                snapshot.surface(),
                snapshot.clock_hz(),
                snapshot.impulse_positions(),
            )
            .unwrap();
        let mut expected = adf.clone();
        if valid {
            expected[..512].fill(payload);
        }
        assert_eq!(current, expected);
    }
}

#[test]
fn a_quick_slot_inside_the_trailing_gap_keeps_only_sectors_from_the_still_open_gate() {
    let mut m = mounted(VideoStandard::Pal, 0, &vec![0; FORMATTED_DISK_BYTES]);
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
    let written = take_changes(&mut m.floppy);
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0].sectors,
        [RecordedSector {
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
    assert_eq!(take_changes(&mut m.floppy), written);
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
            assert_eq!(m.floppy.take_activity(), [true, false, false, false]);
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
fn seek_reverse_and_side_selection_return_the_recorded_sector_on_each_surface() {
    let standard = VideoStandard::Pal;
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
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
        assert_eq!(decode_amiga_sector(&sector), Ok((track, 0, [track; 512])));
    }
}
