//! Extended ADF track collection across sustained writes and drive transitions.

#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/extended_adf.rs"]
mod extended_adf;
#[path = "support/packed_disk.rs"]
mod packed_disk;
#[path = "support/track_recording.rs"]
mod track_recording;

use common::capture;
use config::{VideoStandard, FLOPPY_DRIVE_COUNT};
use drive::ScheduledFloppy;
use extended_adf::image;
use floppy_image::DiskImageFormat;
use machine_loop::floppy as drive;
use packed_disk::{apply_track, collect_tracks, prepared_disk};
use track_recording::{next_index, nominal_index, set_bit};

#[test]
fn full_turn_changes_at_the_raw_density_limit_are_collected_after_closure() {
    const COUNT: u32 = 160_000;
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut drive = ScheduledFloppy::new(standard);
        drive.enable_floppy_recording_observer();
        let mut current = image(&[(1, COUNT, vec![0xff; 20_000])]);
        drive
            .drive_mut(0)
            .insert_disk(prepared_disk(&current, standard).unwrap());
        nominal_index(&mut drive, standard);
        let lap = standard.color_clock_hz() / 5;
        let format = DiskImageFormat::from_bytes(&current).unwrap();
        let count: u32 = if standard == VideoStandard::Pal {
            101_339
        } else {
            102_272
        };
        let mut expected = vec![0; 20_000];

        // First erase the whole turn. On the next turn record a pulse at bit 7's boundary.
        capture(&mut drive, |inputs| inputs.write_enable_high = false);
        for clock in (0..lap).step_by(72_000) {
            // Collection during the full turn leaves the current gate open.
            assert!(collect_tracks(&mut drive).is_empty());
            let remaining = lap - clock;
            for _ in 0..remaining.min(72_000) {
                drive.step_cck();
            }
        }
        let pulse_tick = (8 * lap).div_ceil(COUNT);
        for tick in 1..=pulse_tick {
            capture(&mut drive, |inputs| {
                inputs.write_data_high = tick != pulse_tick
            });
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        assert_eq!(drive.pending_track_count(), Some(1));
        let recordings = collect_tracks(&mut drive);
        assert_eq!(recordings.len(), 1);
        assert_eq!(recordings[0].impulse_positions(), &[pulse_tick]);
        // The pulse at the old bit 7 boundary projects to bit 4 on the new grid.
        set_bit(&mut expected, 4, true);
        assert!(apply_track(&format, &mut current, &recordings[0], standard).unwrap());
        expected[count.div_ceil(8) as usize..].fill(0xff);
        if standard == VideoStandard::Pal {
            expected[12_667] = 0x1f;
        }
        assert_eq!(current, image(&[(1, count, expected.clone())]));
        assert!(collect_tracks(&mut drive).is_empty());

        // Start another collection interval and erase the one remaining pulse.
        next_index(&mut drive, standard);
        capture(&mut drive, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = true;
        });
        for _ in 0..pulse_tick {
            drive.step_cck();
        }
        capture(&mut drive, |inputs| inputs.write_enable_high = true);
        drive.step_cck();
        let recordings = collect_tracks(&mut drive);
        assert_eq!(recordings.len(), 1);
        assert!(recordings[0].impulse_positions().is_empty());
        assert!(apply_track(&format, &mut current, &recordings[0], standard).unwrap());
        set_bit(&mut expected, 4, false);
        assert_eq!(current, image(&[(1, count, expected)]));
        assert!(collect_tracks(&mut drive).is_empty());
    }
}

#[test]
fn head_changes_and_reset_collect_both_surfaces_of_each_remaining_mount() {
    const COUNT: u32 = 160_000;
    let empty = (1, COUNT, vec![0; 20_000]);
    let original = image(&[empty.clone(), empty.clone()]);
    let standard = VideoStandard::Pal;
    let format = DiskImageFormat::from_bytes(&original).unwrap();
    let normalized = (1, 101_339, vec![0; 20_000]);
    let mut changed = normalized.clone();
    set_bit(&mut changed.2, 101_338, true);
    let first = image(&[changed.clone(), empty.clone()]);
    let erased = image(&[normalized.clone(), empty.clone()]);
    let both = image(&[normalized, changed]);
    let mut drives = ScheduledFloppy::new(standard);
    drives.enable_floppy_recording_observer();
    drives.set_connections([true; 4]).unwrap();
    for index in 0..FLOPPY_DRIVE_COUNT {
        drives
            .drive_mut(index)
            .insert_disk(prepared_disk(&original, standard).unwrap());
    }
    for _ in 0..2 {
        capture(&mut drives, |inputs| inputs.control = 0x7f);
        drives.step_cck();
        capture(&mut drives, |inputs| inputs.control = 0x07);
        for _ in 0..standard.color_clock_hz().div_ceil(2) {
            drives.step_cck();
        }
        assert!(drives.drives().iter().all(|drive| drive.is_ready()));
        next_index(&mut drives, standard);
        capture(&mut drives, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = false;
        });
        drives.step_cck();
        assert!(collect_tracks(&mut drives).is_empty());
        capture(&mut drives, |inputs| inputs.write_enable_high = true);
        drives.step_cck();

        // Read and collect a copy of the earlier version before reopening the write.
        next_index(&mut drives, standard);
        drives.step_cck();
        assert!(!drives.pins.read_data_high);
        let earlier = collect_tracks(&mut drives.clone());
        assert_eq!(earlier.len(), 4);
        for (drive, record) in earlier.iter().enumerate() {
            assert_eq!((record.drive, record.surface), (drive, 0));
            assert_eq!(record.impulse_positions(), [1]);
            let mut file = original.clone();
            assert!(apply_track(&format, &mut file, record, standard).unwrap());
            assert_eq!(file, first);
        }

        next_index(&mut drives, standard);
        capture(&mut drives, |inputs| {
            inputs.write_enable_high = false;
            inputs.write_data_high = true;
        });
        drives.step_cck();
        assert_eq!(drives.pending_track_count(), Some(4));
        assert!(collect_tracks(&mut drives).is_empty());
        for drive in 0..4 {
            let surface = &drives.tracks(drive).as_ref().unwrap()[0];
            assert!(surface
                .impulse_positions(standard.color_clock_hz())
                .is_empty());
        }

        // The side change closes four erasures and reset closes four new writes.
        capture(&mut drives, |inputs| {
            inputs.control = 0x03;
            inputs.write_data_high = false;
        });
        drives.step_cck();
        drives.reset();
        assert_eq!(drives.pending_track_count(), Some(8));
        let mut before_removal = collect_tracks(&mut drives.clone());
        assert_eq!(before_removal.len(), 8);
        before_removal.sort_by_key(|track| (track.drive, track.surface));

        drives.drive_mut(0).eject_disk();
        drives
            .drive_mut(1)
            .insert_disk(prepared_disk(&image(&[(1, 16, vec![0xa4, 0x55])]), standard).unwrap());
        assert_eq!(drives.pending_track_count(), Some(4));
        let mut after_removal = collect_tracks(&mut drives);
        after_removal.sort_by_key(|track| (track.drive, track.surface));
        assert_eq!(after_removal, before_removal[4..]);
        assert!(collect_tracks(&mut drives).is_empty());

        for (drive, pair) in before_removal.chunks_exact(2).enumerate() {
            let erasure = &pair[0];
            let second_head = &pair[1];
            assert_eq!((erasure.drive, erasure.surface), (drive, 0));
            assert_eq!((second_head.drive, second_head.surface), (drive, 1));
            assert!(erasure.impulse_positions().is_empty());
            assert_eq!(second_head.impulse_positions(), [2]);

            let mut file = first.clone();
            assert!(apply_track(&format, &mut file, erasure, standard).unwrap());
            assert_eq!(file, erased);
            assert!(apply_track(&format, &mut file, second_head, standard).unwrap());
            assert_eq!(file, both);
        }
        for index in 0..4 {
            drives
                .drive_mut(index)
                .insert_disk(prepared_disk(&original, standard).unwrap());
        }
    }
}

// The trailing edge of bit i occurs at (i + 1) / count revolutions.
// The oracle advances through those edges independently of the drive's clock integrator.
fn four_recording_drives(
    standard: VideoStandard,
    files: &[Vec<u8>; 4],
) -> Result<ScheduledFloppy, String> {
    let mut drives = ScheduledFloppy::new(standard);
    assert!(drives.set_connections([true; 4]).is_ok());
    drives.enable_floppy_recording_observer();
    for (index, file) in files.iter().enumerate() {
        drives
            .drive_mut(index)
            .insert_disk(prepared_disk(file, standard)?);
    }
    capture(&mut drives, |pins| pins.control = 0x7f);
    drives.step_cck();
    capture(&mut drives, |pins| pins.control = 0x07);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        drives.step_cck();
    }
    next_index(&mut drives, standard);
    Ok(drives)
}

#[test]
fn four_carried_turns_and_a_full_playback_interval_keep_each_collected_track() {
    const BITS: u32 = 128;
    const INTERVAL_CCKS: u32 = 144_000;
    let standard = VideoStandard::Ntsc;
    let lap = standard.color_clock_hz() / 5;
    let mut files: [_; 4] =
        std::array::from_fn(|index| image(&[(1, BITS, vec![0x11 << index; 16])]));
    let mut drives =
        four_recording_drives(standard, &files).expect("prepare four recording drives");
    let formats = files
        .each_ref()
        .map(|file| DiskImageFormat::from_bytes(file).unwrap());
    capture(&mut drives, |pins| pins.write_enable_high = false);
    for _ in 0..lap {
        drives.step_cck();
    }
    assert!(collect_tracks(&mut drives).is_empty());
    // The full turns were still open at collection. Close them on the first
    // clock of the new interval and record a pulse at the next bit boundary.
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    let erased = collect_tracks(&mut drives);
    assert_eq!(erased.len(), 4);
    let mut expected = vec![0; 12_784];
    for (drive, track) in erased.iter().enumerate() {
        assert_eq!((track.drive, track.surface), (drive, 0));
        assert!(track.impulse_positions().is_empty());
        assert!(apply_track(&formats[drive], &mut files[drive], track, standard).unwrap());
        assert_eq!(files[drive], image(&[(1, 102_272, expected.clone())]));
    }

    let pulse_tick = lap.div_ceil(BITS);
    for tick in 2..INTERVAL_CCKS {
        capture(&mut drives, |pins| {
            pins.write_enable_high = false;
            pins.write_data_high = tick != pulse_tick;
        });
        drives.step_cck();
    }
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    assert_eq!(drives.pending_track_count(), Some(4));
    // The written transition is readable before collection.
    next_index(&mut drives, standard);
    for _ in 0..pulse_tick {
        drives.step_cck();
    }
    assert!(!drives.pins.read_data_high);

    drives.enable_floppy_recording_observer();
    let written = collect_tracks(&mut drives);
    assert_eq!(written.len(), 4);
    set_bit(&mut expected, 798, true);
    for (drive, track) in written.iter().enumerate() {
        assert_eq!((track.drive, track.surface), (drive, 0));
        assert_eq!(track.impulse_positions(), [pulse_tick]);
        assert!(apply_track(&formats[drive], &mut files[drive], track, standard).unwrap());
        assert_eq!(files[drive], image(&[(1, 102_272, expected.clone())]));
    }

    // Erase the pulse at the same angle on the next turn.
    next_index(&mut drives, standard);
    capture(&mut drives, |pins| {
        pins.write_enable_high = false;
        pins.write_data_high = true;
    });
    for _ in 0..pulse_tick {
        drives.step_cck();
    }
    capture(&mut drives, |pins| pins.write_enable_high = true);
    drives.step_cck();
    assert_eq!(drives.pending_track_count(), Some(4));
    let erased = collect_tracks(&mut drives);
    assert_eq!(erased.len(), 4);
    set_bit(&mut expected, 798, false);
    for (drive, track) in erased.iter().enumerate() {
        assert_eq!((track.drive, track.surface), (drive, 0));
        assert!(track.impulse_positions().is_empty());
        assert!(apply_track(&formats[drive], &mut files[drive], track, standard).unwrap());
        assert_eq!(files[drive], image(&[(1, 102_272, expected.clone())]));
    }
    assert!(collect_tracks(&mut drives).is_empty());
}
