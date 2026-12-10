//! Ordinary ADF tracks retain the clock bits at every sector and gap join.

#[path = "../../floppy/tests/common/mod.rs"]
mod common;
#[path = "../../machine_loop/tests/floppy_media_dma/patterns.rs"]
mod patterns;

use common::spin_to_index;
use drive::{ScheduledFloppy, Track};
use floppy as drive;
use floppy_image::{mfm::decode_amiga_sector, prepare_adf, FORMATTED_DISK_BYTES};

#[test]
fn sector_and_gap_clock_joins_follow_a_final_payload_one() {
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    for sector in adf.chunks_exact_mut(512) {
        sector[511] = 1;
    }
    let standard = config::VideoStandard::Pal;
    let mut controller = ScheduledFloppy::new(standard);
    controller
        .drive_mut(0)
        .insert_disk(prepare_adf(&adf).unwrap());
    spin_to_index(&mut controller, standard);
    let hz = u64::from(standard.color_clock_hz());
    let mut bits = Vec::new();
    for tick in 1..=hz / 5 {
        controller.step_cck();
        if tick * 500_000 / hz != (tick - 1) * 500_000 / hz {
            bits.push(!controller.pins.read_data_high);
        }
    }
    let bytes: Vec<u8> = bits
        .chunks_exact(8)
        .map(|b| b.iter().fold(0, |v, one| (v << 1) | u8::from(*one)))
        .collect();
    assert_eq!(bytes.len(), 12_500);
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
    let tracks = prepare_adf(&vec![0; FORMATTED_DISK_BYTES])
        .unwrap()
        .into_tracks();
    let revolutions = [
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin"),
        include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_1.bin"),
    ];
    for (surface, expected) in revolutions.into_iter().enumerate() {
        assert!(tracks[surface] == Track::from_nominal_cells(expected).unwrap());
        assert_eq!(&patterns::zero_track(surface as u8), expected);
    }
}

#[test]
fn prepared_seek_markers_decode_to_the_expected_sector_on_each_surface() {
    let mut adf = vec![0; FORMATTED_DISK_BYTES];
    for (surface, track) in adf.chunks_exact_mut(11 * 512).enumerate() {
        track[..512].fill(surface as u8);
    }
    let tracks = prepare_adf(&adf).unwrap().into_tracks();
    for surface in [6, 7] {
        let raw = patterns::marked_track(surface);
        assert!(tracks[usize::from(surface)] == Track::from_nominal_cells(&raw).unwrap());
        assert_eq!(
            decode_amiga_sector(&raw[..1088]),
            Ok((surface, 0, [surface; 512]))
        );
    }
}
