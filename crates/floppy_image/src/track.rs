//! Prepared track data and clock geometry for the image codec.

use super::magnetic::raw_bit_location;
use config::VideoStandard;

const TURNS_PER_SECOND: u32 = 5;
pub const FAST_CELL_CCK: u32 = 7;

/// Packed transition bits, most significant bit first, prepared for insertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedTrack {
    /// An unformatted surface with no track payload.
    Empty,
    /// Seven-CCK cells with the INDEX splice for the receiving video standard.
    Sector { packed_bits: Vec<u8> },
    /// The declared number of cells spaced uniformly over one turn.
    Raw {
        bit_count: u32,
        packed_bits: Vec<u8>,
    },
}

impl PreparedTrack {
    pub(super) fn matches(&self, source: &Self, sector_bits: u32) -> bool {
        match (self, source) {
            (Self::Empty, Self::Empty) => true,
            (
                Self::Sector { packed_bits },
                Self::Sector {
                    packed_bits: source,
                },
            ) => equal_meaningful_bits(packed_bits, source, sector_bits),
            (
                Self::Raw {
                    bit_count,
                    packed_bits,
                },
                Self::Raw {
                    bit_count: source_count,
                    packed_bits: source,
                },
            ) => {
                bit_count == source_count && equal_meaningful_bits(packed_bits, source, *bit_count)
            }
            _ => false,
        }
    }
}

fn equal_meaningful_bits(left: &[u8], right: &[u8], count: u32) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let complete = (count / u8::BITS) as usize;
    let tail = count % u8::BITS;
    left[..complete] == right[..complete]
        && (tail == 0 || (left[complete] ^ right[complete]) >> (u8::BITS - tail) == 0)
}

/// A completed recording on the writer's seven-CCK grid.
#[derive(Clone, Copy, Debug)]
pub struct RecordedTrack<'a> {
    pub standard: VideoStandard,
    /// All cells on the writer's grid, most significant bit first.
    pub packed_bits: &'a [u8],
    /// Additional off-grid pulses in increasing nominal CCKs from INDEX.
    /// Position zero is INDEX itself. On-grid pulses belong in `packed_bits`.
    pub exceptional_positions: &'a [u32],
}

#[derive(Clone, Copy)]
pub struct SevenCckGrid {
    pub turn_cck: u32,
    pub bit_count: u32,
    first_boundary: u32,
}

impl SevenCckGrid {
    pub fn new(standard: VideoStandard) -> Self {
        let turn_cck = standard.color_clock_hz() / TURNS_PER_SECOND;
        Self {
            turn_cck,
            bit_count: turn_cck / FAST_CELL_CCK,
            first_boundary: (turn_cck % FAST_CELL_CCK) / 2 + FAST_CELL_CCK,
        }
    }

    fn boundary(self, bit: u32) -> u32 {
        self.first_boundary + bit * FAST_CELL_CCK
    }

    fn is_boundary(self, position: u32) -> bool {
        position >= self.first_boundary
            && position <= self.boundary(self.bit_count - 1)
            && (position - self.first_boundary).is_multiple_of(FAST_CELL_CCK)
    }

    pub fn validate(self, recording: RecordedTrack<'_>) -> Result<(), String> {
        if recording.packed_bits.len() != self.bit_count.div_ceil(u8::BITS) as usize {
            return Err(
                "The packed magnetic track length does not match the video standard".into(),
            );
        }
        let positions = recording.exceptional_positions;
        if positions.windows(2).any(|pair| pair[0] >= pair[1])
            || positions
                .iter()
                .any(|&position| position >= self.turn_cck || self.is_boundary(position))
        {
            return Err("Expected increasing off-grid magnetic positions within one turn".into());
        }
        Ok(())
    }

    pub fn impulses(self, recording: RecordedTrack<'_>) -> impl Iterator<Item = u32> + '_ {
        let mut packed = (0..self.bit_count)
            .filter_map(move |bit| {
                let (byte, flag) = raw_bit_location(bit);
                (recording.packed_bits[byte] & flag != 0).then(|| self.boundary(bit))
            })
            .peekable();
        let mut exceptional = recording.exceptional_positions.iter().copied().peekable();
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
