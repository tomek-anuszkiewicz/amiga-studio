//! Nominal-speed track geometry shared by the drive and disk image codec.

pub const TURNS_PER_SECOND: u32 = 5;
pub const CELL_CCK: u32 = 7;

#[inline]
pub const fn nominal_turn_cck(clock_hz: u32) -> u32 {
    clock_hz / TURNS_PER_SECOND
}

/// Number of evenly spaced trailing boundaries crossed by this tick.
#[inline]
pub fn uniform_bits_at(tick: u32, bits: u32, turn: u32) -> u32 {
    (u64::from(tick) * u64::from(bits) / u64::from(turn)) as u32
}

/// First tick to reach the trailing boundary, with the last cell at the next INDEX.
#[inline]
pub fn uniform_boundary(bit: u32, bits: u32, turn: u32) -> u32 {
    (u64::from(bit + 1) * u64::from(turn)).div_ceil(u64::from(bits)) as u32
}

/// Local grid for synthesized reads and recording, with angle zero at INDEX.
#[derive(Clone, Copy, Debug)]
pub struct UniformTrackGrid {
    turn_cck: u32,
    bit_count: u32,
}

impl UniformTrackGrid {
    #[inline]
    pub const fn new(clock_hz: u32) -> Self {
        let turn_cck = nominal_turn_cck(clock_hz);
        Self {
            turn_cck,
            bit_count: turn_cck / CELL_CCK,
        }
    }

    pub const fn turn_cck(self) -> u32 {
        self.turn_cck
    }

    pub const fn bit_count(self) -> u32 {
        self.bit_count
    }

    pub const fn off_grid_count(self) -> u32 {
        self.turn_cck - self.bit_count
    }

    /// Angular CCK within the turn, with the last cell's crossing at zero.
    #[inline]
    pub fn boundary(self, bit: u32) -> u32 {
        if bit + 1 == self.bit_count {
            0
        } else {
            uniform_boundary(bit, self.bit_count, self.turn_cck)
        }
    }

    /// Count of cell boundaries strictly before this angle, including INDEX.
    #[inline]
    pub fn cells_before(self, tick: u32) -> u32 {
        if tick == 0 {
            0
        } else {
            1 + uniform_bits_at(tick - 1, self.bit_count, self.turn_cck)
        }
    }

    /// A cell index at a boundary, or the index among off-grid positions.
    /// The tick must be within the turn.
    #[inline]
    pub fn position(self, tick: u32) -> Result<u32, u32> {
        if tick == 0 {
            return Ok(self.bit_count - 1);
        }
        let count = u64::from(self.bit_count);
        let turn = u64::from(self.turn_cck);
        let scaled_tick = u64::from(tick) * count;
        let cells = (scaled_tick / turn) as u32;
        // The remainder is below one cell increment only at a crossing.
        if scaled_tick % turn < count {
            Ok(cells - 1)
        } else {
            // INDEX and the other earlier crossings do not occupy off-grid positions.
            Err(tick - 1 - cells)
        }
    }

    /// Angular CCK at the given off-grid position index.
    #[inline]
    pub fn exceptional_tick(self, bit: u32) -> u32 {
        // Through tick t there are ceil(t * off_grid_count / turn_cck) off-grid ticks.
        uniform_bits_at(bit, self.turn_cck, self.off_grid_count()) + 1
    }
}
