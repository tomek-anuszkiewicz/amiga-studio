#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/extended_adf.rs"]
mod extended_adf;
#[path = "support/packed_disk.rs"]
mod packed_disk;
#[path = "support/prepared_tracks.rs"]
mod prepared_tracks;
#[path = "support/track_recording.rs"]
mod track_recording;

use common::capture;
use config::VideoStandard;
use drive::{ScheduledFloppy, TrackTiming};
use floppy_image::{
    mfm::decode_amiga_sector, prepare_tracks, prepare_tracks_with_format, validate_adf,
    DiskImageFormat, PreparedTrack, RecordedTrack, FORMATTED_DISK_BYTES, MAX_ADF_BYTES,
};
use machine_loop::floppy as drive;
use packed_disk::{apply_track, collect_tracks, prepared_disk};
use prepared_tracks::prepared_tracks_match_adf;
use track_recording::{bit, next_index, nominal_index, read_one_turn, set_bit};

use extended_adf::{image, malformed_images};

const PAL_TURN_CCKS: u64 = 709_379;
const PAL_SECTOR_CELLS: u64 = 101_339;

fn pal_sector_cell_crossing(cell: u64) -> u64 {
    ((cell + 1) * PAL_TURN_CCKS).div_ceil(PAL_SECTOR_CELLS)
}

#[test]
fn a_later_complete_raw_track_includes_an_earlier_uncommitted_change() {
    let standard = VideoStandard::Pal;
    let other = (1, 9, vec![0x10, 0xf7]);
    let original = image(&[(1, 16, vec![0, 0x09, 0xd7, 0x65]), other.clone()]);
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&original, standard).unwrap());
    drive.enable_floppy_recording_observer();
    nominal_index(&mut drive, standard);

    let mut at = 0;
    let mut tracks = Vec::new();
    for pulse_at in [7, 14] {
        for _ in at + 1..pulse_at {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = false;
        });
        drive.step_cck();
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        at = pulse_at + 1;
        let mut collected = collect_tracks(&mut drive);
        assert_eq!(collected.len(), 1);
        assert_eq!((collected[0].drive, collected[0].surface), (0, 0));
        tracks.append(&mut collected);
    }
    assert_eq!(tracks[0].exceptional_positions, [7]);
    assert_eq!(tracks[1].exceptional_positions, [7, 14]);
    let mut expected = vec![0xaa; 12_668];
    expected[..3].copy_from_slice(&[0, 0x09, 0x2a]);
    expected[12_667] = 0xa0;
    let grid_pulses: Vec<_> = (0..101_339)
        .filter(|&cell| bit(&expected, cell))
        .map(|cell| (pal_sector_cell_crossing(u64::from(cell)) % PAL_TURN_CCKS) as u32)
        .collect();
    let mut first_pulses = vec![7];
    first_pulses.extend_from_slice(&grid_pulses);
    let mut final_pulses = vec![7, 14];
    final_pulses.extend_from_slice(&grid_pulses);
    first_pulses.sort_unstable();
    final_pulses.sort_unstable();
    assert_eq!(tracks[0].impulse_positions(), first_pulses);
    assert_eq!(tracks[1].impulse_positions(), final_pulses);

    let format = DiskImageFormat::from_bytes(&original).unwrap();
    let mut first_commit = original.clone();
    expected[0] = 0x80;
    assert!(apply_track(&format, &mut first_commit, &tracks[0], standard).unwrap());
    assert_eq!(
        first_commit,
        image(&[(1, 101_339, expected.clone()), other.clone()])
    );

    // The later collection carries the earlier pulse even when its publication failed.
    expected[0] = 0xc0;
    let final_image = image(&[(1, 101_339, expected), other]);
    for mut confirmed in [original, first_commit] {
        assert!(apply_track(&format, &mut confirmed, &tracks[1], standard).unwrap());
        assert_eq!(confirmed, final_image);
    }
}

#[test]
fn malformed_extended_adfs_are_rejected_before_track_preparation() {
    let mut padded = vec![0; FORMATTED_DISK_BYTES];
    padded[..8].copy_from_slice(b"UAE--ADF");

    let valid = image(&[(1, 8, vec![0x18, 0x71])]);
    let mut malformed = malformed_images(&valid);
    malformed.push((padded, "older UAE--ADF"));
    malformed.push((
        vec![0; FORMATTED_DISK_BYTES - 1],
        "Unsupported ADF length: 901119 bytes",
    ));
    let mut surplus = image(&vec![(1, 0, vec![0; 2]); 166]);
    surplus[12 + 165 * 12 + 3] = 2;
    malformed.push((surplus, "track 165: unsupported track type"));
    let format = DiskImageFormat::from_bytes(&valid).unwrap();
    let bits = vec![0; 12_668];
    let recording = RecordedTrack {
        standard: VideoStandard::Pal,
        packed_bits: &bits,
        exceptional_positions: &[],
    };
    for (mut bad, reason) in malformed {
        assert!(validate_adf(&bad).unwrap_err().contains(reason), "{reason}");
        assert!(
            prepare_tracks_with_format(&bad, VideoStandard::Pal)
                .unwrap_err()
                .contains(reason),
            "{reason}"
        );
        assert!(prepare_tracks(&bad, VideoStandard::Pal)
            .unwrap_err()
            .contains(reason));
        let original = bad.clone();
        assert!(format
            .apply_recorded_track(&mut bad, 0, recording)
            .unwrap_err()
            .contains(reason));
        assert_eq!(bad, original);
    }
}

#[test]
fn mixed_packed_media_preserves_declared_raw_counts_and_ignores_padding() {
    let ordinary = vec![0x26; FORMATTED_DISK_BYTES];
    for (standard, matching_count) in [
        (VideoStandard::Pal, 101_339),
        (VideoStandard::Ntsc, 102_272),
    ] {
        let ordinary_tracks = prepare_tracks(&ordinary, standard).unwrap();
        let PreparedTrack::Sector { packed_bits } = &ordinary_tracks[0] else {
            panic!("ordinary track is sector-backed");
        };
        let mut entries = vec![
            (0, 45_056, ordinary[..11 * 512].to_vec()),
            (1, matching_count, packed_bits.clone()),
            (1, 0, vec![0x7f, 0x81]),
        ];
        for count in [99_995_u32, 100_807, 102_807] {
            let used = count.div_ceil(8) as usize;
            let mut raw = vec![0; used.next_multiple_of(2) + 2];
            raw[0] = 0x40;
            for bit in 0..16 {
                set_bit(&mut raw, 253 + bit, 0xd57a & (1 << (15 - bit)) != 0);
            }
            raw[used - 1] = 0xff;
            raw[used..].fill(0x53);
            entries.push((1, count, raw));
        }
        let source = image(&entries);
        let (mut tracks, _) = prepare_tracks_with_format(&source, standard).unwrap();
        assert_eq!(tracks.len(), 160);
        assert_eq!(tracks[0], ordinary_tracks[0]);
        assert_eq!(
            tracks[1],
            PreparedTrack::Raw {
                bit_count: matching_count,
                packed_bits: packed_bits.clone()
            }
        );
        assert!(matches!(tracks[2], PreparedTrack::Empty));
        for (index, (_, bit_count, data)) in entries.iter().enumerate().skip(3) {
            let PreparedTrack::Raw {
                bit_count: actual_count,
                packed_bits,
            } = &tracks[index]
            else {
                panic!("declared raw track retained");
            };
            assert_eq!(actual_count, bit_count);
            assert_eq!(packed_bits.len(), bit_count.div_ceil(8) as usize);
            for index in 0..*bit_count {
                assert_eq!(bit(packed_bits, index), bit(data, index));
            }
            assert_eq!(packed_bits.last().unwrap() & (0xff >> (bit_count % 8)), 0);
        }
        assert!(tracks[6..]
            .iter()
            .all(|track| *track == PreparedTrack::Empty));
        assert!(prepared_tracks_match_adf(&tracks, &source, standard).unwrap());
        tracks[1] = ordinary_tracks[0].clone();
        assert!(!prepared_tracks_match_adf(&tracks, &source, standard).unwrap());
    }
}

#[test]
fn packed_raw_update_grows_only_the_selected_allocation_and_reopens_on_both_clocks() {
    let later = (1, 15, vec![0x31, 0xbd, 0x44, 0x52]);
    for (standard, count, size, turn) in [
        (VideoStandard::Pal, 101_339, 12_668, 709_379),
        (VideoStandard::Ntsc, 102_272, 12_784, 715_909),
    ] {
        for (old_kind, old_count, allocation) in [
            (1, 99_995, 12_500),
            (1, 99_995, 13_002),
            (1, 102_807, 13_002),
            (0, 45_056, 13_002),
            (1, 0, 13_002),
        ] {
            let old_data = vec![0x57; allocation];
            let mut entries = vec![(1, 0, vec![0x2a, 0xc5]); 166];
            entries[0] = (old_kind, old_count, old_data.clone());
            entries[1] = later.clone();
            entries[2] = (0, 45_056, vec![0x86; 11 * 512]);
            entries[164] = (1, 16, vec![0xa5, 0xc3]);
            let source = image(&entries);
            let mut packed = vec![0; size];
            set_bit(&mut packed, 253, true);
            set_bit(&mut packed, count as usize / 2, true);
            // These exact off-grid pulses straddle INDEX and project to the
            // first and final bits, respectively.
            let recording = RecordedTrack {
                standard,
                packed_bits: &packed,
                exceptional_positions: &[7, turn - 1],
            };
            let format = DiskImageFormat::from_bytes(&source).unwrap();
            let mut current = source;
            assert!(format
                .apply_recorded_track(&mut current, 0, recording)
                .unwrap());

            let mut expected = old_data;
            expected.resize(allocation.max(size), 0);
            let tail = expected[size - 1];
            expected[..size].copy_from_slice(&packed);
            set_bit(&mut expected, 0, true);
            set_bit(&mut expected, count as usize - 1, true);
            if standard == VideoStandard::Pal {
                expected[size - 1] |= tail & 0x1f;
            }
            entries[0] = (1, count, expected.clone());
            assert_eq!(current, image(&entries));
            assert!(!format
                .apply_recorded_track(&mut current, 0, recording)
                .unwrap());

            for receive in [VideoStandard::Pal, VideoStandard::Ntsc] {
                let prepared = prepare_tracks(&current, receive).unwrap();
                let PreparedTrack::Raw {
                    bit_count,
                    packed_bits,
                } = &prepared[0]
                else {
                    panic!("saved recording reopens with its declared raw spacing");
                };
                assert_eq!(*bit_count, count);
                for index in 0..count {
                    assert_eq!(bit(packed_bits, index), bit(&expected, index));
                }
            }
        }
    }
}

#[test]
fn packed_raw_projection_failures_leave_the_complete_image_intact() {
    let standard = VideoStandard::Pal;
    let source = image(&[(1, 16, vec![0, 9])]);
    let format = DiskImageFormat::from_bytes(&source).unwrap();
    let mut packed = vec![0; 12_668];
    set_bit(&mut packed, 0, true);
    let mut current = source.clone();
    assert!(format
        .apply_recorded_track(
            &mut current,
            0,
            RecordedTrack {
                standard,
                packed_bits: &packed,
                exceptional_positions: &[7],
            }
        )
        .unwrap_err()
        .contains("track 0, bit 0"));
    assert_eq!(current, source);
    let recording = RecordedTrack {
        standard,
        packed_bits: &packed,
        exceptional_positions: &[],
    };
    assert!(format
        .apply_recorded_track(&mut current, 1, recording)
        .unwrap_err()
        .contains("no descriptor"));
    assert_eq!(current, source);
    assert!(format
        .apply_recorded_track(&mut current, 0, recording)
        .unwrap());

    let over_limit = image(&[(1, 16, vec![0, 9]), (1, 0, vec![0x55; MAX_ADF_BYTES - 38])]);
    assert_eq!(over_limit.len(), MAX_ADF_BYTES);
    let mut current = over_limit.clone();
    let format = DiskImageFormat::from_bytes(&current).unwrap();
    assert!(format
        .apply_recorded_track(&mut current, 0, recording)
        .unwrap_err()
        .contains("32 MiB limit"));
    assert_eq!(current, over_limit);
}

#[test]
fn prepared_raw_drive_keeps_the_gate_edge_pulse_when_file_projection_collides() {
    let standard = VideoStandard::Pal;
    let raw = (1, 16, vec![0x80, 0]);
    let trailing = (1, 13, vec![0x5b, 0xa3, 0x7d, 0x41]);
    let original = image(&[raw, trailing.clone()]);
    let format = DiskImageFormat::from_bytes(&original).unwrap();
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&original, standard).unwrap());
    drive.enable_floppy_recording_observer();
    nominal_index(&mut drive, standard);
    assert_eq!(read_one_turn(&mut drive, 16, standard), vec![0x80, 0]);

    // The first accepted sample normalizes the prefix. It records at CCK 7,
    // while the first normalized cell's original pulse survives at CCK 8.
    let hz = standard.color_clock_hz();
    for pulse in [true, false] {
        let live_track = &drive.tracks(0).as_ref().unwrap()[0];
        let before = if pulse {
            TrackTiming::Uniform
        } else {
            TrackTiming::Grid { clock_hz: hz }
        };
        assert_eq!(live_track.timing(), before);
        assert_eq!(live_track.pulse_at(7, hz), !pulse);
        for _ in 1..7 {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = !pulse;
        });
        drive.step_cck();
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let tracks = collect_tracks(&mut drive);
        assert_eq!(tracks.len(), 1);
        let track = &tracks[0];
        assert_eq!((track.drive, track.surface), (0, 0));
        let live_track = &drive.tracks(0).as_ref().unwrap()[0];
        assert_eq!(live_track.timing(), TrackTiming::Grid { clock_hz: hz });
        assert_eq!(live_track.pulse_at(7, hz), pulse);
        assert_eq!(
            &track.impulse_positions()[..if pulse { 3 } else { 2 }],
            if pulse { &[0, 7, 8][..] } else { &[0, 8][..] }
        );

        let mut current = original.clone();
        if pulse {
            assert!(apply_track(&format, &mut current, track, standard)
                .unwrap_err()
                .contains("track 0, bit 0"));
            assert_eq!(current, original);
        } else {
            let mut expected = vec![0xaa; 12_668];
            expected[..2].copy_from_slice(&[0x80, 0]);
            expected[12_667] = 0xa0;
            assert!(apply_track(&format, &mut current, track, standard).unwrap());
            assert_eq!(
                current,
                image(&[(1, 101_339, expected.clone()), trailing.clone()])
            );
            for receiving_standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
                let mut reopened = ScheduledFloppy::new(receiving_standard);
                reopened
                    .drive_mut(0)
                    .insert_disk(prepared_disk(&current, receiving_standard).unwrap());
                nominal_index(&mut reopened, receiving_standard);
                assert_eq!(
                    read_one_turn(&mut reopened, 101_339, receiving_standard),
                    expected
                );
            }
        }

        // The live pulse positions are still observable before any host service.
        next_index(&mut drive, standard);
        for at in 1..=10 {
            drive.step_cck();
            assert_eq!(!drive.pins.read_data_high, (pulse && at == 7) || at == 8);
        }
        next_index(&mut drive, standard);
    }
}

#[test]
fn non_byte_aligned_track_wraps_and_only_recorded_bits_change_in_the_reopened_image() {
    const COUNT: u32 = 100_806;
    let mut data: Vec<u8> = (0..12_612).map(|i| (i * 17 + 0x25) as u8).collect();
    data[0] = 0x91;
    // An unaligned custom sync, independent of AmigaDOS.
    for b in 0..16 {
        set_bit(&mut data, 253 + b, 0xd57a & (1 << (15 - b)) != 0);
    }
    data[12_600] = 0xb3; // six meaningful high bits, two low padding bits
    let other = (1, 15, vec![0x31, 0xbc, 0x44, 0x52]);
    let current = image(&[(1, COUNT, data.clone()), other.clone()]);
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(prepared_disk(&current, standard).unwrap());
        nominal_index(&mut drive, standard);
        let turn = read_one_turn(&mut drive, COUNT, standard);
        for i in 0..COUNT {
            assert_eq!(bit(&turn, i), bit(&data, i), "raw bit {i}");
        }
        if standard == VideoStandard::Ntsc {
            continue;
        }
        drive.enable_floppy_recording_observer();
        for _ in 0..709_379 - 11 {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = false);
        for t in -10..=18 {
            capture(&mut drive, |inputs| {
                inputs.write_data_high = ![-6, 2, 16].contains(&t)
            });
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let tracks = collect_tracks(&mut drive);
        assert_eq!(tracks.len(), 1);
        assert!(collect_tracks(&mut drive).is_empty());
        let track = &tracks[0];
        assert_eq!((track.drive, track.surface), (0, 0));
        let live_track = &drive.tracks(0).as_ref().unwrap()[0];
        for t in -10_i32..=18 {
            let tick = t.rem_euclid(709_379) as u32;
            assert_eq!(
                live_track.pulse_at(tick, standard.color_clock_hz()),
                [-6, 2, 16].contains(&t),
                "CCK {tick}"
            );
        }
        let format = DiskImageFormat::from_bytes(&current).unwrap();
        let apply = |target: &mut Vec<u8>| apply_track(&format, target, track, standard);

        let mut wrong_family = vec![0xe7; FORMATTED_DISK_BYTES];
        assert!(apply(&mut wrong_family)
            .unwrap_err()
            .contains("format changed"));
        assert_eq!(wrong_family, vec![0xe7; FORMATTED_DISK_BYTES]);
        let mut wrong_geometry = current.clone();
        wrong_geometry[20..24].copy_from_slice(&(COUNT - 2).to_be_bytes());
        let before = wrong_geometry.clone();
        assert!(apply(&mut wrong_geometry)
            .unwrap_err()
            .contains("raw track length changed"));
        assert_eq!(wrong_geometry, before);

        let mut later = other.clone();
        later.2[3] = 0x75;
        let mut reopened = image(&[(1, COUNT, data.clone()), later.clone()]);
        let mut expected = data[..12_601].to_vec();
        // The final source bit is zero, so the first gap clock follows it.
        expected[12_600] = (expected[12_600] & 0xfc) | 0x02;
        expected.resize(12_668, 0xaa);
        expected[12_667] = 0xa0;
        for (index, value) in [(101_337, true), (101_338, true), (0, false), (1, true)] {
            set_bit(&mut expected, index, value);
        }
        assert!(apply(&mut reopened).unwrap());
        assert!(!apply(&mut reopened).unwrap());
        assert_eq!(reopened, image(&[(1, 101_339, expected.clone()), later]));
        for receiving_standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
            let mut installed = ScheduledFloppy::new(receiving_standard);
            installed
                .drive_mut(0)
                .insert_disk(prepared_disk(&reopened, receiving_standard).unwrap());
            nominal_index(&mut installed, receiving_standard);
            assert_eq!(
                read_one_turn(&mut installed, 101_339, receiving_standard),
                expected
            );
        }
    }

    // The original first packed bit normalizes to CCK 8. CCK 6 maps to the
    // same file bit while both pulses survive in the drive.
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&current, standard).unwrap());
    nominal_index(&mut drive, standard);
    drive.enable_floppy_recording_observer();
    for _ in 0..5 {
        drive.step_cck();
    }
    capture(&mut drive, |inputs| {
        inputs.write_enable_high = false;
        inputs.write_data_high = false;
    });
    drive.step_cck();
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
    let tracks = collect_tracks(&mut drive);
    assert_eq!(tracks.len(), 1);
    assert_eq!(&tracks[0].impulse_positions()[..3], &[0, 6, 8]);
    let format = DiskImageFormat::from_bytes(&current).unwrap();
    let mut preserved = current.clone();
    for _ in 0..2 {
        assert!(apply_track(&format, &mut preserved, &tracks[0], standard)
            .unwrap_err()
            .contains("track 0, bit 0"));
        assert_eq!(preserved, current);
    }
}

#[test]
fn recording_a_normal_entry_grows_it_and_preserves_the_other_165_descriptors_and_allocations() {
    let mut entries = vec![(1, 0, vec![0x2a, 0xc5]); 166];
    entries[0] = (0, 0, vec![0x22; 11 * 512]);
    entries[1] = (1, 21, vec![0x4b, 0x35, 0xd6, 0xa4]);
    entries[2] = (0, 45_056, vec![0x86; 11 * 512]);
    entries[164] = (1, 16, vec![0xa5, 0xc3]);
    let original = image(&entries);
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&original, standard).unwrap());
    nominal_index(&mut drive, standard);
    let mut source = vec![0; 12_668];
    let mut next_cell = 0;
    for tick in 1..=PAL_TURN_CCKS {
        drive.step_cck();
        if tick == pal_sector_cell_crossing(next_cell) {
            set_bit(&mut source, next_cell as usize, !drive.pins.read_data_high);
            next_cell += 1;
        } else {
            assert!(drive.pins.read_data_high);
        }
    }
    assert_eq!(
        decode_amiga_sector(&source[..1088]).unwrap(),
        (0, 0, [0x22; 512])
    );
    drive.enable_floppy_recording_observer();
    // Force bits 0..3 to 0011. The recorded pulses project to bits 2 and 3.
    let mut expected_raw = source.clone();
    for (i, value) in [false, false, true, true].into_iter().enumerate() {
        set_bit(&mut expected_raw, i, value);
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = false);
    for t in 1..=31 {
        capture(&mut drive, |inputs| {
            inputs.write_data_high = ![22, 29].contains(&t)
        });
        drive.step_cck();
    }
    capture(&mut drive, |inputs| inputs.write_enable_high = true);
    drive.step_cck();
    let tracks = collect_tracks(&mut drive);
    assert_eq!(tracks.len(), 1);
    let track = &tracks[0];
    assert_eq!((track.drive, track.surface), (0, 0));
    let format = DiskImageFormat::from_bytes(&original).unwrap();
    // Descriptor 165 is beyond the drive's two heads. It still participates
    // in validating the whole replacement and the whole publication target.
    let mut bad = original.clone();
    bad[12 + 165 * 12 + 3] = 2;
    let before = bad.clone();
    for failure in [
        validate_adf(&bad).unwrap_err(),
        prepare_tracks(&bad, standard).unwrap_err(),
        apply_track(&format, &mut bad, track, standard).unwrap_err(),
    ] {
        assert!(failure.contains("unsupported track type"));
    }
    assert_eq!(bad, before);

    let mut current = original.clone();
    assert!(apply_track(&format, &mut current, track, standard).unwrap());
    entries[0] = (1, 101_339, expected_raw);
    assert_eq!(current, image(&entries));
    // On the other side the second allocation still delivers all 21 actual bits.
    capture(&mut drive, |inputs| inputs.control = 0x73);
    for _ in 0..500 {
        drive.step_cck();
    }
    next_index(&mut drive, standard);
    let side = read_one_turn(&mut drive, 21, standard);
    for i in 0..21 {
        assert_eq!(bit(&side, i), bit(&entries[1].2, i));
    }
}

#[test]
fn the_same_magnetic_gap_erasure_publishes_only_to_the_extended_image() {
    let ordinary = vec![0; FORMATTED_DISK_BYTES];
    let packed = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    let mut extended = image(&[(0, 0, vec![0; 11 * 512])]);
    let standard = VideoStandard::Pal;
    let hz = u64::from(standard.color_clock_hz());
    let mut controllers = [&ordinary, &extended].map(|bytes| {
        let mut drive = ScheduledFloppy::new(standard);
        drive
            .drive_mut(0)
            .insert_disk(prepared_disk(bytes, standard).unwrap());
        drive.enable_floppy_recording_observer();
        nominal_index(&mut drive, standard);
        drive
    });

    // The first cell of byte 12,300 is in the gap after all eleven sectors.
    // 0xAA starts with a pulse, which the gate erases at its trailing edge.
    let cell = 98_400;
    assert_eq!(packed[12_300], 0xaa);
    let tick = pal_sector_cell_crossing(cell);
    for drive in &mut controllers {
        for _ in 1..tick {
            drive.step_cck();
        }
        capture(drive, |pins| pins.write_enable_high = false);
        drive.step_cck();
        capture(drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
    }
    let ordinary_changes = collect_tracks(&mut controllers[0]);
    let extended_changes = collect_tracks(&mut controllers[1]);
    assert_eq!(ordinary_changes.len(), 1);
    assert_eq!(extended_changes.len(), 1);
    assert_eq!(ordinary_changes[0], extended_changes[0]);

    let ordinary_format = DiskImageFormat::from_bytes(&ordinary).unwrap();
    let extended_format = DiskImageFormat::from_bytes(&extended).unwrap();
    let mut ordinary_output = ordinary.clone();
    assert!(!apply_track(
        &ordinary_format,
        &mut ordinary_output,
        &ordinary_changes[0],
        standard
    )
    .unwrap());
    assert_eq!(ordinary_output, ordinary);

    let mut expected = packed.to_vec();
    expected.resize(12_668, 0xaa);
    expected[12_667] = 0xa0;
    expected[12_300] = 0x2a;
    assert!(apply_track(
        &extended_format,
        &mut extended,
        &extended_changes[0],
        standard
    )
    .unwrap());
    assert_eq!(extended, image(&[(1, 101_339, expected)]));
    let [ordinary_drive, extended_drive] = &mut controllers;
    next_index(ordinary_drive, standard);
    next_index(extended_drive, standard);
    for _ in 0..hz / 5 {
        ordinary_drive.step_cck();
        extended_drive.step_cck();
        assert_eq!(ordinary_drive.pins, extended_drive.pins);
    }
}

#[test]
fn recording_on_an_omitted_surface_requires_its_descriptor_before_publication() {
    const NOMINAL_CELLS: u32 = 100_000;
    const PULSE_CELL: u64 = 10;

    let first = (1, 13, vec![0xa6, 0xcb, 0x17, 0x39]);
    let original = image(&[first.clone()]);
    let format = DiskImageFormat::from_bytes(&original).unwrap();
    let standard = VideoStandard::Pal;
    let mut drive = ScheduledFloppy::new(standard);
    drive
        .drive_mut(0)
        .insert_disk(prepared_disk(&original, standard).unwrap());
    drive.enable_floppy_recording_observer();
    nominal_index(&mut drive, standard);
    capture(&mut drive, |pins| pins.control = 0x73);
    next_index(&mut drive, standard);
    assert_eq!(drive.drive(0).side, 1);
    assert_eq!(
        read_one_turn(&mut drive, NOMINAL_CELLS, standard),
        vec![0; 12_500]
    );

    // The eleventh nominal cell ends at the first CCK at or beyond 11/100,000
    // of a revolution from INDEX. First visit it without a pulse, then write one.
    let lap = u64::from(standard.color_clock_hz() / 5);
    let write_tick = ((PULSE_CELL + 1) * lap).div_ceil(u64::from(NOMINAL_CELLS));
    for pulse in [false, true] {
        assert!(!drive.tracks(0).as_ref().unwrap()[1]
            .pulse_at(write_tick as u32, standard.color_clock_hz()));
        for _ in 1..write_tick {
            drive.step_cck();
        }
        capture(&mut drive, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = !pulse;
        });
        drive.step_cck();
        assert_eq!(
            drive.tracks(0).as_ref().unwrap()[1]
                .pulse_at(write_tick as u32, standard.color_clock_hz()),
            pulse
        );
        capture(&mut drive, |pins| pins.write_enable_high = true);
        drive.step_cck();
        assert_eq!(drive.pending_track_count(), Some(usize::from(pulse)));
        next_index(&mut drive, standard);
    }

    // The first erasure left the surface silent, so only the pulse is collected.
    let changes = collect_tracks(&mut drive);
    assert_eq!(changes.len(), 1);
    let recording = &changes[0];
    assert_eq!((recording.drive, recording.surface), (0, 1));
    assert_eq!(recording.impulse_positions(), [write_tick as u32]);
    let mut current = original.clone();
    assert_eq!(
        apply_track(&format, &mut current, recording, standard).unwrap_err(),
        "The current UAE-1ADF has no descriptor for the recorded surface"
    );
    assert_eq!(current, original);

    // The missing descriptor leaves the live pulse intact for this turn.
    for tick in 1..=709_379 {
        drive.step_cck();
        assert_eq!(!drive.pins.read_data_high, tick == write_tick);
    }
    let mut added = vec![0; 12_668];
    let padding = [0x51, 0x84, 0xef, 0x27];
    added.extend(padding);
    let mut repaired = image(&[first.clone(), (1, 101_339, added.clone())]);
    added[1] = 0x20; // The pulse projects to cell 10, the third bit of byte 1.
    assert!(apply_track(&format, &mut repaired, recording, standard).unwrap());
    assert_eq!(repaired, image(&[first, (1, 101_339, added)]));
}
