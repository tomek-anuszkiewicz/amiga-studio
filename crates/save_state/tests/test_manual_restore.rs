//! Manual loads rebuild current file media and resume the saved DMA and drive clocks.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../machine_loop/tests/common/mod.rs"]
mod common;
#[path = "disk_image/dma_fixture.rs"]
mod dma_fixture;
#[path = "../../machine_loop/tests/floppy_media_dma/fixture.rs"]
mod fixture;
#[path = "support/sector_disk.rs"]
mod sector_disk;

use config::{custom_reg, VideoStandard};
use dma_fixture::{labeled_sector, mounted, reading};
use fixture::{align_to_index, collect_tracks, complete, finish_sector, start_dma, write_sector};
use machine_loop::A500Machine;
use save_state::machine::PreparedDisk;
use save_state::{DiskSource, ManualProgress, MediaSources, RestoreSources};
use sector_disk::DISK_PAYLOAD_BYTES;

#[derive(Debug, PartialEq, Eq)]
struct RecordedSector {
    track: u8,
    sector: u8,
    data: [u8; 512],
}

struct FloppyRecording {
    drive: usize,
    sectors: Vec<RecordedSector>,
}

impl FloppyRecording {
    fn apply_to(&self, image: &mut [u8]) {
        for sector in &self.sectors {
            let offset = (usize::from(sector.track) * 11 + usize::from(sector.sector)) * 512;
            image[offset..offset + 512].copy_from_slice(&sector.data);
        }
    }
}

fn take_changes(
    machine: &mut A500Machine,
    current_images: [Option<&[u8]>; 4],
) -> Vec<FloppyRecording> {
    let mut changes = Vec::new();
    machine.floppy.collect_changed_tracks(|change| {
        let surface = change.surface as u8;
        let image = current_images[change.drive].expect("changed drive has current source bytes");
        let sectors = sector_disk::payloads(change.track, change.clock_hz, surface)
            .into_iter()
            .enumerate()
            .filter_map(|(number, data)| {
                let data = data?;
                let offset = (change.surface * 11 + number) * 512;
                (data != image[offset..offset + 512]).then_some(RecordedSector {
                    track: surface,
                    sector: number as u8,
                    data,
                })
            })
            .collect();
        changes.push(FloppyRecording {
            drive: change.drive,
            sectors,
        });
    });
    changes
}

fn sources(adfs: [Option<&[u8]>; 4]) -> MediaSources {
    MediaSources {
        disks: adfs.map(|adf| adf.map(|_| DiskSource { locator: None })),
        ..Default::default()
    }
}

fn capture(machine: &A500Machine, adfs: [Option<&[u8]>; 4]) -> ManualProgress {
    ManualProgress::capture(machine, &sources(adfs)).unwrap()
}

fn load(live: &mut A500Machine, saved: &ManualProgress, adfs: [Option<&[u8]>; 4]) {
    for (saved, adf) in saved.saved_drives().into_iter().zip(adfs) {
        assert_eq!(saved.inserted, adf.is_some());
    }
    let standard = saved.video_standard();
    let sources = RestoreSources {
        disks: adfs.map(|adf| {
            adf.map(|payload| {
                PreparedDisk::from_tracks(sector_disk::tracks(standard, payload), None).unwrap()
            })
        }),
        ..RestoreSources::default()
    };
    live.load_owned_state(*saved.restore(sources).unwrap());
}

fn set_disk_dma(machine: &mut A500Machine, value: u16) {
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, value));
}

fn advance_until(machine: &mut A500Machine, condition: impl Fn(&A500Machine) -> bool) {
    for _ in 0..120_000 {
        if condition(machine) {
            return;
        }
        machine.step_cck();
    }
    panic!("disk transfer timed out");
}

fn disk_write_in_flight(machine: &A500Machine) -> bool {
    let paula = &machine.memory_bus.paula;
    // A paused transfer or queued serializer data can outlast the write gate.
    (paula.is_dsk_write() && paula.dma_active)
        || paula.pins.disk_write_enable
        || serde_json::to_value(&paula.disk).unwrap()["write_draining"]
            .as_bool()
            .unwrap()
}

fn finish_with_reference(live: &mut A500Machine, original: &mut A500Machine) {
    let mut gate_seen = false;
    for _ in 0..120_000 {
        original.step_cck();
        live.step_cck();
        assert_eq!(live.memory_bus.agnus.dskpt, original.memory_bus.agnus.dskpt);
        assert_eq!(
            live.memory_bus.paula.dsklen,
            original.memory_bus.paula.dsklen
        );
        assert_eq!(
            live.memory_bus.paula.disk.buffered_words(),
            original.memory_bus.paula.disk.buffered_words()
        );
        assert_eq!(
            live.memory_bus.paula.interrupts.intreq & 2,
            original.memory_bus.paula.interrupts.intreq & 2
        );
        assert_eq!(
            live.memory_bus.paula.pins.disk_write_enable,
            original.memory_bus.paula.pins.disk_write_enable
        );
        assert_eq!(
            live.memory_bus.paula.pins.disk_write_high,
            original.memory_bus.paula.pins.disk_write_high
        );
        assert_eq!(
            live.floppy.pins.write_data_high,
            original.floppy.pins.write_data_high
        );
        assert_eq!(
            live.floppy.pins.write_enable_high,
            original.floppy.pins.write_enable_high
        );
        gate_seen |= !original.floppy.pins.write_enable_high;
        if gate_seen && original.floppy.pins.write_enable_high && !disk_write_in_flight(original) {
            break;
        }
    }
    assert!(gate_seen && live.floppy.pins.write_enable_high && !disk_write_in_flight(live));
    assert_ne!(live.memory_bus.paula.interrupts.intreq & 2, 0);
    assert_eq!(live.memory_bus.paula.dsklen & 0x3fff, 0);
}

fn resume_tail(
    live: &mut A500Machine,
    saved: &ManualProgress,
    reference: &A500Machine,
    paused: bool,
) {
    let current_adf = vec![0x65; DISK_PAYLOAD_BYTES];
    let track = sector_disk::tracks(saved.video_standard(), &current_adf).remove(0);
    for replay in 0..2 {
        let mut original = reference.clone();
        load(live, saved, [Some(&current_adf), None, None, None]);
        assert_eq!(live.cck, original.cck);
        if replay == 1 {
            // A full snapshot also carries the overlaid samples and pending gate.
            live.load_owned_state(live.save_state());
        }
        if paused {
            set_disk_dma(&mut original, 0x8010);
            set_disk_dma(live, 0x8010);
        }
        finish_with_reference(live, &mut original);
        assert_ne!(live.floppy.tracks(0).as_ref().unwrap()[0], track);
        assert!(take_changes(live, [Some(&current_adf), None, None, None])
            .iter()
            .all(|recording| recording.sectors.is_empty()));
        assert!(collect_tracks(live).is_empty());
    }
}

#[test]
fn manual_restore_continues_queued_paused_and_draining_writes_on_rebuilt_tracks() {
    let mut m = mounted(VideoStandard::Pal, 0, &vec![0; DISK_PAYLOAD_BYTES]);
    m.floppy.enable_floppy_recording_observer();
    write_sector(&mut m, &[0xff; 40]);
    advance_until(&mut m, |m| m.memory_bus.paula.pins.disk_write_enable);
    assert!(m.floppy.pins.write_enable_high);
    assert!(m
        .floppy
        .pins
        .incoming
        .is_some_and(|input| !input.write_enable_high));
    let queued = m.clone();

    set_disk_dma(&mut m, 0x0010);
    advance_until(&mut m, |m| {
        m.memory_bus.paula.dma_enables & 0x10 == 0
            && m.floppy.pins.write_enable_high
            && !m.memory_bus.paula.pins.disk_write_enable
    });
    assert!(m.memory_bus.paula.dma_active);
    let paused = m.clone();
    set_disk_dma(&mut m, 0x8010);
    advance_until(&mut m, |m| !m.memory_bus.paula.dma_active);
    assert_eq!(m.memory_bus.paula.dsklen & 0x3fff, 0);
    assert!(m.memory_bus.paula.disk.buffered_words() > 0);
    let draining = m.clone();
    advance_until(&mut m, |m| {
        m.floppy.pins.write_enable_high && !disk_write_in_flight(m)
    });
    assert!(!collect_tracks(&mut m).is_empty());
    m.floppy.drive_mut(0).insert_disk(sector_disk::disk(
        VideoStandard::Pal,
        &vec![0x2b; DISK_PAYLOAD_BYTES],
    ));

    for (saved, channel_paused) in [(queued, false), (paused, true), (draining, false)] {
        resume_tail(
            &mut m,
            &capture(
                &saved,
                [Some(&vec![0; DISK_PAYLOAD_BYTES]), None, None, None],
            ),
            &saved,
            channel_paused,
        );
    }
    align_to_index(&mut m, VideoStandard::Pal);
    let data = [0x61; 512];
    write_sector(&mut m, &labeled_sector(0, &data));
    finish_sector(&mut m);
    let updates = take_changes(
        &mut m,
        [Some(&vec![0x65; DISK_PAYLOAD_BYTES]), None, None, None],
    );
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].drive, 0);
    assert_eq!(
        updates[0].sectors,
        [RecordedSector {
            track: 0,
            sector: 0,
            data
        }]
    );
    assert!(collect_tracks(&mut m).is_empty());
}

#[test]
fn manual_restore_finishes_a_sector_written_across_capture_and_keeps_another_sector_current() {
    let standard = VideoStandard::Pal;
    let original = vec![0; DISK_PAYLOAD_BYTES];
    let payload = std::array::from_fn(|i| (i as u8).wrapping_mul(53).wrapping_add(29));
    let raw = labeled_sector(0, &payload);
    let mut machine = mounted(standard, 0, &original);
    machine.floppy.enable_floppy_recording_observer();
    write_sector(&mut machine, &raw);
    machine.step_cycles(28_000);
    assert!(machine.memory_bus.paula.dma_active && !machine.floppy.pins.write_enable_high);
    assert_ne!(
        machine.floppy.tracks(0).as_ref().unwrap(),
        &sector_disk::tracks(standard, &original)
    );
    let saved_cck = machine.cck;
    let saved = capture(&machine, [Some(&original), None, None, None]);
    let mut reference = machine.clone();
    finish_sector(&mut machine);
    let first = take_changes(&mut machine, [Some(&original), None, None, None]);
    assert_eq!(first.len(), 1);
    let mut current = original;
    first[0].apply_to(&mut current);
    assert_eq!(&current[..512], &payload);
    current[..512].fill(0xe1);
    current[512..1024].fill(0x39);
    load(&mut machine, &saved, [Some(&current), None, None, None]);
    assert_eq!(machine.cck, saved_cck);
    assert!(collect_tracks(&mut machine).is_empty());
    finish_with_reference(&mut machine, &mut reference);
    let mut unobserved = A500Machine::new(machine.config.clone());
    load(&mut unobserved, &saved, [Some(&current), None, None, None]);
    unobserved.step_cycles(machine.cck - saved_cck);
    assert_eq!(unobserved.save_state(), machine.save_state());
    assert!(collect_tracks(&mut unobserved).is_empty());

    // The guest write reaches the next sector's preamble. Check its untouched sync
    // and body at the PAL grid's crossings, which include an eight-CCK cell here.
    let neighbor = sector_disk::sector(0, 1, &[0x39; 512], false);
    let track = &machine.floppy.tracks(0).as_ref().unwrap()[0];
    let clock = standard.color_clock_hz();
    let turn = u64::from(clock / 5);
    let crossing = |cells: u64| (cells * turn).div_ceil(turn / 7) as u32;
    let sync_cell = (sector_disk::SECTOR_BYTES as u64 + 4) * 8;
    let mut previous = crossing(sync_cell);
    let bits = neighbor[4..]
        .iter()
        .flat_map(|byte| (0..8).map(move |bit| byte & (0x80 >> bit) != 0));
    for (bit, pulse) in bits.enumerate() {
        let tick = crossing(sync_cell + bit as u64 + 1);
        for sample in previous + 1..=tick {
            assert_eq!(
                track.pulse_at(sample, clock),
                sample == tick && pulse,
                "neighbor sector at angular CCK {sample}"
            );
        }
        previous = tick;
    }

    let changes = take_changes(&mut machine, [Some(&current), None, None, None]);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].drive, 0);
    assert_eq!(
        changes[0].sectors,
        [RecordedSector {
            track: 0,
            sector: 0,
            data: payload
        }]
    );
    assert!(collect_tracks(&mut machine).is_empty());
    changes[0].apply_to(&mut current);
    assert_eq!(&current[..512], &payload);
    assert_eq!(&current[512..1024], &[0x39; 512]);

    // DMA locks to the first sync word. The second sync and all sector data follow it.
    align_to_index(&mut machine, standard);
    let words = (raw.len() - 6) / 2;
    start_dma(&mut machine, 0x4000, 0x8000 | words as u16, 0x4489);
    let read = complete(&mut machine);
    let actual: Vec<u8> = read
        .into_iter()
        .flat_map(|(_, word)| word.to_be_bytes())
        .collect();
    assert_eq!(actual, raw[6..]);
}

#[test]
fn manual_restore_rebuilds_the_saved_drives_and_resumes_the_saved_ntsc_seek() {
    let mut original = mounted(VideoStandard::Ntsc, 0, &vec![0x11; DISK_PAYLOAD_BYTES]);
    original.step_cycles(3);
    original.memory_bus.cia_b.icr();
    common::cia::write_byte(&mut original, 0xbfd100, 0x74);
    original.step_cycles(10);
    common::cia::write_byte(&mut original, 0xbfd100, 0x75);
    original.step_cycles(397);
    original
        .memory_bus
        .memory
        .write_chip_word_debug(0x4800, 0xb17e);
    assert!(!original.floppy.drive(0).disk_change_flip_flop);
    original
        .floppy
        .set_connections([true, true, false, true])
        .unwrap();
    let external = vec![0x37; DISK_PAYLOAD_BYTES];
    original
        .floppy
        .drive_mut(3)
        .insert_disk(sector_disk::disk(VideoStandard::Ntsc, &external));
    let saved = original.capture_progress(original.floppy.with_track_storage(|_| ()));
    let progress = capture(
        &original,
        [
            Some(&vec![0x11; DISK_PAYLOAD_BYTES]),
            None,
            None,
            Some(&external),
        ],
    );
    let mut live = A500Machine::new(config::A500Config::standard_1mb(VideoStandard::Pal));
    live.floppy
        .set_connections([true, true, true, false])
        .unwrap();
    for (drive, value) in [(0, 0x22), (1, 0x33), (2, 0x44)] {
        live.floppy.drive_mut(drive).insert_disk(sector_disk::disk(
            VideoStandard::Pal,
            &vec![value; DISK_PAYLOAD_BYTES],
        ));
    }
    live.floppy.drive_mut(0).write_protected = true;
    let updated = vec![0xa7; DISK_PAYLOAD_BYTES];
    for _ in 0..2 {
        load(
            &mut live,
            &progress,
            [Some(&updated), None, None, Some(&external)],
        );
        assert_eq!(live.cck, saved.cck);
        assert_eq!(live.cpu.state.d_long(0), saved.cpu.d_long(0));
        assert_eq!(live.memory_bus.memory.read_chip_word_debug(0x4800), 0xb17e);
        assert_eq!(live.config.video_standard(), VideoStandard::Ntsc);
        assert_eq!(live.floppy.with_track_storage(|_| ()), saved.floppy);
        assert_eq!(
            live.floppy.tracks(0).as_ref().unwrap(),
            &sector_disk::tracks(VideoStandard::Ntsc, &updated)
        );
        assert_eq!(
            live.floppy.tracks(3).as_ref().unwrap(),
            &sector_disk::tracks(VideoStandard::Ntsc, &external)
        );
        assert!(live.floppy.tracks(1).is_none() && live.floppy.tracks(2).is_none());
        assert_eq!(live.memory_bus.cia_a.pins, saved.cia_a.pins);
        assert_eq!(live.memory_bus.cia_b.pins, saved.cia_b.pins);
        assert_eq!(live.memory_bus.paula.pins, saved.paula.pins);
        live.step_cycles(2);
        // CHANGE is acknowledged and the writable saved drive has its tab open.
        assert_eq!(live.memory_bus.cia_a.pins.port_a_input & 0x0c, 0x0c);
        assert_eq!(live.memory_bus.cia_b.icr_debug() & 0x10, 0);
    }
    original.step_cycles(2);
    for _ in 0..11_000 {
        original.step_cck();
        live.step_cck();
        assert_eq!(
            live.floppy.drive(0).cylinder,
            original.floppy.drive(0).cylinder
        );
        assert_eq!(live.floppy.pins.index_high, original.floppy.pins.index_high);
        if original.floppy.drive(0).cylinder == 1 {
            break;
        }
    }
    assert_eq!(live.floppy.drive(0).cylinder, 1);
}

#[test]
fn restoring_a_spinning_empty_drive_keeps_it_empty_without_an_index_interrupt() {
    let standard = VideoStandard::Pal;
    let adf = vec![0x75; DISK_PAYLOAD_BYTES];
    let mut machine = mounted(standard, 0, &adf);
    machine.step_cycles(3);
    assert_eq!(machine.memory_bus.cia_b.icr() & 0x10, 0x10);
    machine.floppy.drive_mut(0).eject_disk();
    machine.step_cycles(4);
    assert!(machine.floppy.pins.index_high && machine.memory_bus.cia_b.pins.flag_high);
    let empty = capture(&machine, [None; 4]);

    machine
        .floppy
        .drive_mut(0)
        .insert_disk(sector_disk::disk(standard, &adf));
    load(&mut machine, &empty, [None; 4]);
    assert!(!machine.floppy.drive(0).disk_inserted);
    machine.step_cycles(u64::from(standard.color_clock_hz() / 5) + 4);
    assert!(machine.floppy.pins.index_high && machine.memory_bus.cia_b.pins.flag_high);
    assert_eq!(machine.memory_bus.cia_b.icr() & 0x10, 0);
}

#[test]
fn restored_spinning_media_reaches_the_next_index_at_the_saved_phase() {
    let standard = VideoStandard::Pal;
    let adf = vec![0x29; DISK_PAYLOAD_BYTES];
    let mut original = mounted(standard, 0, &adf);
    // The fixture ends on the leading INDEX edge. Capture just past the aperture.
    let elapsed = 20_000;
    original.step_cycles(elapsed);
    assert_eq!(original.memory_bus.cia_b.icr() & 0x10, 0x10);
    assert!(original.floppy.pins.index_high && original.memory_bus.cia_b.pins.flag_high);
    let saved = capture(&original, [Some(&adf), None, None, None]);
    let mut live = A500Machine::new(config::A500Config::standard_1mb(VideoStandard::Ntsc));
    load(&mut live, &saved, [Some(&adf), None, None, None]);
    let remaining = u64::from(standard.color_clock_hz() / 5) - elapsed;
    live.step_cycles(remaining - 2);
    original.step_cycles(remaining - 2);
    assert_eq!(live.memory_bus.cia_b.icr() & 0x10, 0);
    assert!(live.floppy.pins.index_high);
    for _ in 0..6 {
        live.step_cck();
        original.step_cck();
        assert_eq!(live.floppy.pins.index_high, original.floppy.pins.index_high);
        assert_eq!(
            live.memory_bus.cia_b.pins.flag_high,
            original.memory_bus.cia_b.pins.flag_high
        );
    }
    assert!(!live.floppy.pins.index_high);
    assert_eq!(live.memory_bus.cia_b.icr() & 0x10, 0x10);
}

#[test]
fn manual_restore_delivers_buffered_read_words_before_reading_the_rebuilt_track() {
    let mut original = reading(VideoStandard::Pal, 0, 140);
    advance_until(&mut original, |m| {
        m.memory_bus.agnus.dskpt >= 0x2060 && m.memory_bus.paula.disk.buffered_words() > 0
    });
    let pending = original.memory_bus.paula.disk.buffered_words();
    let mut live = A500Machine::new(original.config.clone());
    let updated = vec![0xff; DISK_PAYLOAD_BYTES];
    load(
        &mut live,
        &capture(
            &original,
            [Some(&vec![0; DISK_PAYLOAD_BYTES]), None, None, None],
        ),
        [Some(&updated), None, None, None],
    );
    let uninterrupted = complete(&mut original);
    let resumed = complete(&mut live);
    assert_eq!(resumed.len(), uninterrupted.len());
    // These payload words were already in Paula's FIFO when the player saved.
    assert_eq!(resumed[..pending], uninterrupted[..pending]);
    assert!(resumed[..pending].iter().all(|&(_, word)| word == 0xaaaa));
    assert_eq!(uninterrupted.last().unwrap().1, 0xaaaa);
    assert_eq!(resumed.last().unwrap().1, 0x5555);
}
