use super::patterns::{
    circular_writes, labeled_write_with_mixed_tail, marked_track, trailing_gap_write, zero_track,
};
use super::{
    advance_drive_clock, align_to_index, collect_tracks, common, complete, finish_sector, mounted,
};
use super::{sector_dma_phase, start_dma, write_sector, A500Machine, A500State, VideoStandard};
use machine_loop::floppy::{FloppyDisk, Track};

fn disk_with_tracks(track: impl FnMut(u8) -> Track) -> FloppyDisk {
    FloppyDisk::from_tracks((0..160).map(track).collect()).unwrap()
}

fn sector_disk(standard: VideoStandard, track_pattern: fn(u8) -> [u8; 12_500]) -> FloppyDisk {
    disk_with_tracks(|surface| common::sector_track(standard, &track_pattern(surface)))
}

fn reading(standard: VideoStandard, side: u8, words: u16) -> A500Machine {
    let mut machine = mounted(standard, side, sector_disk(standard, zero_track));
    // Keep an earlier word queued as the last word of the 13-word read arrives.
    machine.memory_bus.agnus.hpos = sector_dma_phase(standard, 120, 64 + 11 * 16);
    start_dma(&mut machine, 0x2000, 0x8000 | words, 0x4489);
    machine
}

// The codec tests replay these same cells. Check the actual DMA waveform and
// the untouched remainder of the track before interpreting the cells as sectors.
fn assert_recorded_track(
    track: &Track,
    original: &Track,
    clock_hz: u32,
    first_tick: u32,
    count: u32,
    raw: &[u8],
) {
    let lap = clock_hz / 5;
    for offset in 0..lap {
        let tick = (first_tick + offset) % lap;
        let expected = if offset < count {
            let bit = (offset / 7) as usize;
            offset % 7 == 0 && raw[bit / 8] & (0x80 >> (bit % 8)) != 0
        } else {
            original.pulse_at(tick, clock_hz)
        };
        assert_eq!(
            track.pulse_at(tick, clock_hz),
            expected,
            "angular CCK {tick}"
        );
    }
}

fn observe_write_start(m: &mut A500Machine, origin: u64) -> u64 {
    for _ in 0..1_000 {
        let released = m.floppy.pins.write_enable_high;
        m.step_cck();
        if released && !m.floppy.pins.write_enable_high {
            assert_eq!(m.cck - origin, 213);
            return m.cck;
        }
    }
    panic!("write gate did not open");
}

#[test]
fn protected_dma_preserves_raw_media_and_restored_writable_dma_closes_once() {
    let raw = labeled_write_with_mixed_tail();
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, sector_disk(standard, zero_track));
    m.floppy.enable_floppy_recording_observer();
    let mut protected = m.clone();
    protected.floppy.drive_mut(0).write_protected = true;
    let drive = protected.floppy.drive(0);
    assert!(drive.selected && drive.is_ready());
    write_sector(&mut protected, &raw);
    assert_eq!(protected.memory_bus.cia_a.pins.port_a_input & 8, 0);
    finish_sector(&mut protected);
    assert_eq!(protected.memory_bus.agnus.dskpt, 0x2000 + raw.len() as u32);
    assert_ne!(protected.memory_bus.paula.intreqr() & 2, 0);
    assert!(collect_tracks(&mut protected).is_empty());
    assert_eq!(protected.floppy.tracks(0), m.floppy.tracks(0));

    let origin = m.cck;
    write_sector(&mut m, &raw);
    assert_eq!(m.memory_bus.cia_a.pins.port_a_input & 8, 8);
    let first = observe_write_start(&mut m, origin);
    m.step_cycles(origin + 28_000 + 6 - m.cck);
    assert!(m.memory_bus.paula.dma_active && !m.floppy.pins.write_enable_high);
    let mut resumed = A500Machine::new(config::A500Config::default());
    resumed.floppy.enable_floppy_recording_observer();
    resumed.load_owned_state(m.save_state());
    assert_eq!(resumed.floppy.pending_track_count(), Some(0));
    resumed
        .floppy
        .restore_floppy_recording_progress(m.floppy.floppy_recording_progress());
    assert_eq!(resumed.floppy.pending_track_count(), Some(1));
    assert!(collect_tracks(&mut resumed).is_empty());
    finish_sector(&mut m);
    finish_sector(&mut resumed);
    let count = raw.len() as u32 * 8 * 7;
    assert_eq!(m.cck - first, u64::from(count));
    assert_eq!(resumed.cck, m.cck);
    let after_write = m.save_state();
    assert_eq!(after_write, resumed.save_state());

    // Collect the completed write separately from replacing the receiving state.
    let mut stale = resumed.clone();
    let written = collect_tracks(&mut m);
    assert_eq!(written, collect_tracks(&mut resumed));
    assert_eq!(written.len(), 1);
    let (drive, surface, track) = &written[0];
    assert_eq!((*drive, *surface), (0, 0));
    assert_recorded_track(
        track,
        &protected.floppy.tracks(0).as_ref().unwrap()[0],
        standard.color_clock_hz(),
        213,
        count,
        &raw,
    );
    assert!(collect_tracks(&mut m).is_empty());
    assert!(collect_tracks(&mut resumed).is_empty());

    assert_eq!(stale.floppy.pending_track_count(), Some(1));
    stale.load_state(&after_write);
    assert_eq!(stale.floppy.pending_track_count(), Some(0));
    assert!(collect_tracks(&mut stale).is_empty());
    resumed.load_owned_state(after_write);
    resumed.step_cycles(30);
    assert!(
        collect_tracks(&mut resumed).is_empty(),
        "restoring does not replay a completed write"
    );
}

#[test]
fn dma_writes_cross_index_and_close_once_on_the_selected_surface() {
    let standard = VideoStandard::Ntsc;
    let mut start = mounted(standard, 0, sector_disk(standard, zero_track));
    start.floppy.enable_floppy_recording_observer();
    // Write through INDEX from the gap into sector zero.
    advance_drive_clock(&mut start, standard.color_clock_hz() / 5 - 800);
    for raw in circular_writes() {
        let mut m = start.clone();
        let origin = m.cck;
        write_sector(&mut m, &raw);
        let first = observe_write_start(&mut m, origin);
        finish_sector(&mut m);
        let count = raw.len() as u32 * 8 * 7;
        assert_eq!(m.cck - first, u64::from(count));
        let closed = collect_tracks(&mut m);
        assert_eq!(closed.len(), 1);
        let (drive, surface, track) = &closed[0];
        assert_eq!((*drive, *surface), (0, 0));
        let clock_hz = standard.color_clock_hz();
        assert_recorded_track(
            track,
            &start.floppy.tracks(0).as_ref().unwrap()[0],
            clock_hz,
            clock_hz / 5 - 587,
            count,
            &raw,
        );
        assert!(collect_tracks(&mut m).is_empty());
    }
}

#[test]
fn a_quick_slot_inside_the_trailing_gap_restores_only_the_still_open_gate() {
    let mut m = mounted(
        VideoStandard::Pal,
        0,
        sector_disk(VideoStandard::Pal, zero_track),
    );
    m.floppy.enable_floppy_recording_observer();
    // Move logical sector zero away from INDEX and destroy three other headers.
    let raw = trailing_gap_write();
    let original = m.floppy.tracks(0).as_ref().unwrap()[0].clone();
    let origin = m.cck;
    write_sector(&mut m, &raw);
    let first = observe_write_start(&mut m, origin);
    // Sixteen words into the tail, even the three-word FIFO has emitted the sector.
    while m.memory_bus.agnus.dskpt < 0x2000 + 4 * 1088 + 32 {
        m.step_cck();
        assert!(m.memory_bus.paula.dma_active);
    }
    assert!(!m.floppy.pins.write_enable_high);
    let mut quick = m.save_state();
    let progress = m.floppy.floppy_recording_progress();
    let clock_hz = VideoStandard::Pal.color_clock_hz();
    let count = raw.len() as u32 * 8 * 7;
    finish_sector(&mut m);
    let written = collect_tracks(&mut m);
    assert_eq!(written.len(), 1);
    let (drive, surface, track) = &written[0];
    assert_eq!((*drive, *surface), (0, 0));
    assert_recorded_track(track, &original, clock_hz, 213, count, &raw);

    // Rebuild DF0 from a file whose untouched sectors differ from the snapshot.
    let current = sector_disk(VideoStandard::Pal, |surface| {
        let mut track = zero_track(surface);
        let marked = marked_track(surface | 1);
        let sector = 8 * 1088;
        track[sector + 64..sector + 1088].copy_from_slice(&marked[64..1088]);
        track
    })
    .into_tracks();
    let mut current = Some(current);
    quick.floppy = quick
        .floppy
        .with_track_storage(|drive| if drive == 0 { current.take() } else { None });
    let current_track = quick.floppy.drives[0].tracks().as_ref().unwrap()[0].clone();
    assert_ne!(current_track, original);
    let saved_cck = quick.cck;
    let completed_cck = m.cck;
    m.load_owned_state(quick);
    m.floppy.restore_manual_recording_progress(progress);
    assert_eq!(m.cck, saved_cck);
    assert_recorded_track(
        &m.floppy.tracks(0).as_ref().unwrap()[0],
        &current_track,
        clock_hz,
        213,
        (saved_cck - first + 1) as u32,
        &raw,
    );
    assert!(collect_tracks(&mut m).is_empty());
    finish_sector(&mut m);
    assert_eq!(m.cck, completed_cck);
    let restored = collect_tracks(&mut m);
    assert_eq!(restored.len(), 1);
    let (drive, surface, track) = &restored[0];
    assert_eq!((*drive, *surface), (0, 0));
    assert_recorded_track(track, &current_track, clock_hz, 213, count, &raw);
    assert!(collect_tracks(&mut m).is_empty());
}

#[test]
fn prepared_tracks_supply_exact_words_on_both_surfaces_and_video_clocks() {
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
            assert_eq!(m.memory_bus.agnus.dskpt, 0x201a);
            assert_eq!(m.floppy.take_activity(), [true, false, false, false]);
            assert_eq!(m.memory_bus.memory.read_chip_word_debug(0x201a), 0);
            assert_eq!(m.memory_bus.paula.dsklen & 0x3fff, 0);
            assert_eq!(m.memory_bus.paula.interrupts.intreq & 0x1002, 0x1002);
            assert!(m.cpu.state.d_long(0) > 0);
            assert_ne!(m.memory_bus.paula.peek_dskbytr() & 0x8000, 0);
            m.memory_bus.paula.read_dskbytr();
            assert_eq!(m.memory_bus.paula.peek_dskbytr() & 0x8000, 0);
            let pointer = m.memory_bus.agnus.dskpt;
            m.step_cycles(1000);
            assert_eq!(
                m.memory_bus.agnus.dskpt, pointer,
                "completion cannot replay a word"
            );
        }
    }
}

#[test]
fn serialized_mid_transfer_resumes_media_and_exact_completion_cck() {
    let mut m = reading(VideoStandard::Pal, 0, 24);
    while m.memory_bus.agnus.dskpt < 0x2006 {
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
    let raw = disk_with_tracks(|surface| {
        Track::from_packed_revolution(100_000, zero_track(surface).to_vec()).unwrap()
    });
    let mut m = mounted(VideoStandard::Pal, 0, raw);
    m.memory_bus.agnus.hpos = 120;
    start_dma(&mut m, 0x2000, 0x8000 | 6263, 0x4489);
    while m.memory_bus.agnus.dskpt < 0x2004 {
        m.step_cck();
    }
    // Keep the acquired alignment, then retain subsequent sync words as raw data.
    assert!(m.memory_bus.paula.set_adkcon(0x0400));
    complete(&mut m);
    assert_eq!(m.memory_bus.memory.read_chip_word_debug(0x2000), 0x4489);
    let word = |i: u32| m.memory_bus.memory.read_chip_word_debug(0x2002 + i * 2);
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
    assert_eq!(m.memory_bus.agnus.dskpt, 0x2000 + 6263 * 2);
}

#[test]
fn seek_reverse_and_side_selection_return_the_recorded_sector_on_each_surface() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, sector_disk(standard, marked_track));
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
        // Read the entire sector, including the final data word.
        m.memory_bus.agnus.hpos = 120;
        start_dma(&mut m, 0x2000, 0x8000 | 541, 0x4489);
        let mut sector = vec![0xaa, 0xaa, 0xaa, 0xaa, 0x44, 0x89];
        for (_, word) in complete(&mut m) {
            sector.extend(word.to_be_bytes());
        }
        assert_eq!(sector.len(), 1088);
        assert_eq!(sector, marked_track(track)[..1088]);
    }
}
