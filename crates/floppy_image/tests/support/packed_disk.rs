//! Adapt the codec's in-memory media and the drive's completed recording.

#![allow(dead_code)]

use floppy_image::{prepare_tracks, DiskImageFormat, PreparedTrack, RecordedTrack, VideoStandard};
use machine_loop::floppy::{FloppyDisk, MagneticTrackSnapshot, Track};

pub fn prepared_disk(bytes: &[u8], standard: VideoStandard) -> Result<FloppyDisk, String> {
    let tracks = prepare_tracks(bytes, standard)?
        .into_iter()
        .map(|track| match track {
            PreparedTrack::Empty => Ok(Track::silent()),
            PreparedTrack::Sector { packed_bits } => {
                Track::from_sector_cells(standard.color_clock_hz(), packed_bits)
            }
            PreparedTrack::Raw {
                bit_count,
                packed_bits,
            } => Track::from_packed_revolution(bit_count, packed_bits),
        })
        .collect::<Result<_, _>>()?;
    FloppyDisk::from_tracks(tracks)
}

pub fn apply_snapshot(
    format: &DiskImageFormat,
    bytes: &mut Vec<u8>,
    snapshot: &MagneticTrackSnapshot,
    standard: VideoStandard,
) -> Result<bool, String> {
    assert_eq!(snapshot.clock_hz(), standard.color_clock_hz());
    let (packed_bits, exceptional_positions) = snapshot
        .track()
        .recording_cells()
        .ok_or("No packed recording")?;
    format.apply_recorded_track(
        bytes,
        snapshot.surface(),
        RecordedTrack {
            standard,
            packed_bits: &packed_bits,
            exceptional_positions: &exceptional_positions,
        },
    )
}
