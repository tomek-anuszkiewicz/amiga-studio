//! Prepared track data and clock geometry for the image codec.

use super::magnetic::raw_bit_location;
use config::{floppy_geometry::UniformTrackGrid, VideoStandard};

/// Packed transition bits, most significant bit first, prepared for insertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedTrack {
    /// An unformatted surface with no track payload.
    Empty,
    /// Sector cells spaced evenly over a turn for the receiving video standard.
    Sector { packed_bits: Vec<u8> },
    /// The declared number of cells spaced uniformly over one turn.
    Raw {
        bit_count: u32,
        packed_bits: Vec<u8>,
    },
}

/// A completed recording on the local full-turn grid.
#[derive(Clone, Copy, Debug)]
pub struct RecordedTrack<'a> {
    pub standard: VideoStandard,
    /// All cells on the local grid, most significant bit first.
    pub packed_bits: &'a [u8],
    /// Additional off-grid pulses in increasing nominal CCKs from INDEX.
    /// Pulses at cell crossings belong in `packed_bits`, including INDEX.
    pub exceptional_positions: &'a [u32],
}

impl<'a> RecordedTrack<'a> {
    pub(crate) fn validate(self, grid: UniformTrackGrid) -> Result<(), String> {
        if self.packed_bits.len() != grid.bit_count().div_ceil(u8::BITS) as usize {
            return Err(
                "The packed magnetic track length does not match the video standard".into(),
            );
        }
        let positions = self.exceptional_positions;
        if positions.windows(2).any(|pair| pair[0] >= pair[1])
            || positions
                .iter()
                .any(|&position| position >= grid.turn_cck() || grid.position(position).is_ok())
        {
            return Err("Expected increasing off-grid magnetic positions within one turn".into());
        }
        Ok(())
    }

    pub(crate) fn impulses(self, grid: UniformTrackGrid) -> impl Iterator<Item = u32> + 'a {
        // The last packed cell crosses at INDEX and comes first in angular order.
        let last = grid.bit_count() - 1;
        let mut packed = std::iter::once(last)
            .chain(0..last)
            .filter_map(move |bit| {
                let (byte, flag) = raw_bit_location(bit);
                (self.packed_bits[byte] & flag != 0).then(|| grid.boundary(bit))
            })
            .peekable();
        let mut exceptional = self.exceptional_positions.iter().copied().peekable();
        std::iter::from_fn(move || match (packed.peek(), exceptional.peek()) {
            (Some(grid), Some(extra)) if grid < extra => packed.next(),
            (_, Some(_)) => exceptional.next(),
            _ => packed.next(),
        })
    }
}

pub fn clear_padding(bytes: &mut [u8], bit_count: u32) {
    let tail = bit_count % u8::BITS;
    if tail != 0 {
        if let Some(last) = bytes.last_mut() {
            *last &= u8::MAX << (u8::BITS - tail);
        }
    }
}
