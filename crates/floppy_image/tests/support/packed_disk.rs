//! Adapt the codec's in-memory media and the drive's collected tracks.

#![allow(dead_code)]

use floppy_image::{prepare_tracks, DiskImageFormat, PreparedTrack, RecordedTrack, VideoStandard};
use machine_loop::floppy::{FloppyDisk, ScheduledFloppy, Track};

#[derive(Debug, PartialEq, Eq)]
pub struct CollectedTrack {
    pub drive: usize,
    pub surface: usize,
    pub clock_hz: u32,
    pub bit_count: u32,
    pub packed_bits: Vec<u8>,
    pub exceptional_positions: Vec<u32>,
}

impl CollectedTrack {
    pub fn impulse_positions(&self) -> Vec<u32> {
        let turn = u64::from(self.clock_hz / 5);
        let mut positions = self.exceptional_positions.clone();
        positions.extend(
            (0..self.bit_count)
                .filter(|&bit| self.packed_bits[(bit / 8) as usize] & (0x80 >> (bit % 8)) != 0)
                .map(|bit| {
                    ((u64::from(bit + 1) * turn).div_ceil(u64::from(self.bit_count)) % turn) as u32
                }),
        );
        positions.sort_unstable();
        positions
    }
}

pub fn collect_tracks(drives: &mut ScheduledFloppy) -> Vec<CollectedTrack> {
    let mut tracks = Vec::new();
    drives.collect_changed_tracks(|changed| {
        let mut packed_bits = Vec::new();
        let mut exceptional_positions = Vec::new();
        let bit_count = changed.clock_hz / 5 / 7;
        assert_eq!(
            changed
                .track
                .copy_recording_cells(&mut packed_bits, &mut exceptional_positions),
            Some(bit_count),
            "collected track must have its complete packed grid"
        );
        tracks.push(CollectedTrack {
            drive: changed.drive,
            surface: changed.surface,
            clock_hz: changed.clock_hz,
            bit_count,
            packed_bits,
            exceptional_positions,
        });
    });
    tracks
}

pub fn prepared_disk(bytes: &[u8], standard: VideoStandard) -> Result<FloppyDisk, String> {
    let tracks = prepare_tracks(bytes, standard)?
        .into_iter()
        .map(|track| match track {
            PreparedTrack::Empty => Ok(Track::silent()),
            PreparedTrack::Sector { packed_bits } => {
                Track::from_grid_cells(standard.color_clock_hz(), packed_bits)
            }
            PreparedTrack::Raw {
                bit_count,
                packed_bits,
            } => Track::from_packed_revolution(bit_count, packed_bits),
        })
        .collect::<Result<_, _>>()?;
    FloppyDisk::from_tracks(tracks)
}

pub fn apply_track(
    format: &DiskImageFormat,
    bytes: &mut Vec<u8>,
    track: &CollectedTrack,
    standard: VideoStandard,
) -> Result<bool, String> {
    assert_eq!(track.clock_hz, standard.color_clock_hz());
    format.apply_recorded_track(
        bytes,
        track.surface,
        RecordedTrack {
            standard,
            packed_bits: &track.packed_bits,
            exceptional_positions: &track.exceptional_positions,
        },
    )
}
