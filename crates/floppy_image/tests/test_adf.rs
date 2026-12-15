//! Ordinary ADF tracks retain the clock bits at every sector and gap join.

#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "support/packed_disk.rs"]
mod packed_disk;
#[path = "../../machine_loop/tests/floppy_media_dma/patterns.rs"]
mod patterns;
#[path = "support/prepared_tracks.rs"]
mod prepared_tracks;

use common::spin_to_index;
use drive::ScheduledFloppy;
use floppy_image::{
    mfm::decode_amiga_sector, prepare_tracks, DiskImageFormat, PreparedTrack, RecordedTrack,
    VideoStandard, FORMATTED_DISK_BYTES,
};
use machine_loop::floppy as drive;
use packed_disk::prepared_disk;
use prepared_tracks::prepared_tracks_match_adf;

#[test]
fn sector_and_gap_clock_joins_follow_a_final_payload_one() {
    const PAL_TURN_CCKS: u64 = 709_379;
    const PAL_SECTOR_CELLS: u64 = 101_339;

    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    for sector in adf.chunks_exact_mut(512) {
        sector[511] = 1;
    }
    let standard = VideoStandard::Pal;
    let mut controller = ScheduledFloppy::new(standard);
    controller
        .drive_mut(0)
        .insert_disk(prepared_disk(&adf, standard).unwrap());
    spin_to_index(&mut controller, standard);
    let mut bits = Vec::new();
    let mut next_cell = 1;
    for tick in 1..=PAL_TURN_CCKS {
        controller.step_cck();
        if tick == (next_cell * PAL_TURN_CCKS).div_ceil(PAL_SECTOR_CELLS) {
            bits.push(!controller.pins.read_data_high);
            next_cell += 1;
        }
    }
    let bytes: Vec<u8> = bits
        .chunks_exact(8)
        .map(|b| b.iter().fold(0, |v, one| (v << 1) | u8::from(*one)))
        .collect();
    assert_eq!(bits.len(), 101_339);
    assert_eq!(bytes.len(), 12_667);
    for sector in 1..=11 {
        assert_eq!(bytes[sector * 1088 - 1], 0xa9);
        assert_eq!(
            bytes[sector * 1088],
            0x2a,
            "preceding one suppresses next clock"
        );
    }
    assert_eq!(bytes[0], 0xaa, "gap-to-track wrap follows zero");
}

#[test]
fn zero_adf_encodes_both_surfaces_to_the_expected_headers_payloads_and_gaps() {
    let tracks = prepare_tracks(&vec![0; FORMATTED_DISK_BYTES], VideoStandard::Pal).unwrap();
    let revolutions = [
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin"),
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_1.bin"),
    ];
    for (surface, expected) in revolutions.into_iter().enumerate() {
        assert_eq!(
            &sector_bits(&tracks[surface]).unwrap()[..expected.len()],
            expected
        );
        assert_eq!(&patterns::zero_track(surface as u8), expected);
    }
}

#[test]
fn prepared_seek_markers_decode_to_the_expected_sector_on_each_surface() {
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    for (surface, track) in adf.chunks_exact_mut(11 * 512).enumerate() {
        track[..512].fill(surface as u8);
    }
    let tracks = prepare_tracks(&adf, VideoStandard::Pal).unwrap();
    for surface in [6, 7] {
        let raw = patterns::marked_track(surface);
        assert_eq!(
            &sector_bits(&tracks[usize::from(surface)]).unwrap()[..raw.len()],
            &raw
        );
        assert_eq!(
            decode_amiga_sector(&raw[..1088]),
            Ok((surface, 0, [surface; 512]))
        );
    }
}

#[test]
fn packed_sector_tracks_keep_every_sector_and_the_video_specific_gap() {
    let adf = vec![0; FORMATTED_DISK_BYTES];
    let expected_prefixes = [
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin").as_slice(),
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_1.bin").as_slice(),
    ];
    for (standard, size, last, total) in [
        (VideoStandard::Pal, 12_668, 0xa0, 2_026_880),
        (VideoStandard::Ntsc, 12_784, 0xaa, 2_045_440),
    ] {
        let tracks = prepare_tracks(&adf, standard).unwrap();
        assert_eq!(tracks.len(), 160);
        assert_eq!(
            tracks
                .iter()
                .map(|track| sector_bits(track).unwrap().len())
                .sum::<usize>(),
            total
        );
        for (surface, expected) in expected_prefixes.iter().enumerate() {
            let packed = sector_bits(&tracks[surface]).unwrap();
            assert_eq!(packed.len(), size);
            assert_eq!(&packed[..expected.len()], *expected);
            assert!(packed[expected.len()..size - 1].iter().all(|&b| b == 0xaa));
            assert_eq!(packed[size - 1], last);
            for (sector, encoded) in packed[..11 * 1088].chunks_exact(1088).enumerate() {
                assert_eq!(
                    decode_amiga_sector(encoded),
                    Ok((surface as u8, sector as u8, [0; 512]))
                );
            }
        }
        assert!(prepared_tracks_match_adf(&tracks, &adf, standard).unwrap());
        let mut changed_source = adf.clone();
        changed_source[512 + 17] = 0x85;
        assert!(!prepared_tracks_match_adf(&tracks, &changed_source, standard).unwrap());
        let other_standard = if standard == VideoStandard::Pal {
            VideoStandard::Ntsc
        } else {
            VideoStandard::Pal
        };
        assert!(!prepared_tracks_match_adf(&tracks, &adf, other_standard).unwrap());

        let mut wrong_grid = tracks;
        wrong_grid[0] = PreparedTrack::Raw {
            bit_count: if standard == VideoStandard::Pal {
                101_339
            } else {
                102_272
            },
            packed_bits: sector_bits(&wrong_grid[0]).unwrap().to_vec(),
        };
        assert!(!prepared_tracks_match_adf(&wrong_grid, &adf, standard).unwrap());
    }
}

#[test]
fn a_complete_packed_recording_updates_only_a_valid_unique_sector_payload() {
    let image = vec![0; FORMATTED_DISK_BYTES];
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut expected = image.clone();
        expected[512..1_024].fill(0x71);
        let mut packed = sector_bits(&prepare_tracks(&expected, standard).unwrap()[0])
            .unwrap()
            .to_vec();
        // A bad checksum on another sector must leave its file payload intact.
        packed[2 * 1088 + 60] ^= 0x01;
        // An erased clock in the gap cannot produce another sector update.
        packed[12_300] = 0x2a;

        let format = DiskImageFormat::from_bytes(&image).unwrap();
        let recording = RecordedTrack {
            standard,
            packed_bits: &packed,
            exceptional_positions: &[],
        };
        let mut output = image.clone();
        assert!(format
            .apply_recorded_track(&mut output, 0, recording)
            .unwrap());
        assert_eq!(output, expected);
        assert!(!format
            .apply_recorded_track(&mut output, 0, recording)
            .unwrap());
        assert_eq!(output, expected);
    }
}

fn sector_bits(track: &PreparedTrack) -> Option<&[u8]> {
    if let PreparedTrack::Sector { packed_bits } = track {
        Some(packed_bits)
    } else {
        None
    }
}
