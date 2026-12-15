//! Nominal-speed track geometry shared by the drive and disk image codec.

pub const TURNS_PER_SECOND: u32 = 5;
pub const CELL_CCK: u32 = 7;

#[inline]
pub const fn nominal_turn_cck(clock_hz: u32) -> u32 {
    clock_hz / TURNS_PER_SECOND
}

/// Geometry of a synthesized or recorded track, with angle zero at INDEX.
#[derive(Clone, Copy, Debug)]
pub struct SevenCckGrid {
    turn_cck: u32,
    bit_count: u32,
    phase: u32,
}

impl SevenCckGrid {
    #[inline]
    pub const fn new(clock_hz: u32) -> Self {
        let turn_cck = nominal_turn_cck(clock_hz);
        Self {
            turn_cck,
            bit_count: turn_cck / CELL_CCK,
            // Split the remainder around INDEX to center the splice.
            phase: (turn_cck % CELL_CCK) / 2,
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

    /// Angular CCK at the end of a packed cell, counted from zero.
    #[inline]
    pub const fn boundary(self, bit: u32) -> u32 {
        self.phase + CELL_CCK * (bit + 1)
    }

    /// Count of cell boundaries strictly before this angle.
    #[inline]
    pub fn cells_before(self, tick: u32) -> u32 {
        (tick.saturating_sub(self.phase + 1) / CELL_CCK).min(self.bit_count)
    }

    /// A cell index at a boundary, or the index among off-grid positions.
    #[inline]
    pub fn position(self, tick: u32) -> Result<u32, u32> {
        let before = self.cells_before(tick);
        if before < self.bit_count && self.boundary(before) == tick {
            Ok(before)
        } else {
            Err(tick - before)
        }
    }

    /// Angular CCK at the given off-grid position index.
    #[inline]
    pub fn exceptional_tick(self, bit: u32) -> u32 {
        let first = self.boundary(0);
        if bit < first {
            return bit;
        }
        let skipped = ((bit - first) / (CELL_CCK - 1) + 1).min(self.bit_count);
        bit + skipped
    }
}
