//! CCK crossings of packed sector and writer cells.

use super::{next_bit, uniform_bits_at, uniform_boundary};
use config::floppy_geometry::UniformTrackGrid;

#[derive(Clone, Copy)]
pub(super) enum Grid {
    Sector(UniformTrackGrid),
    Writer(UniformTrackGrid),
}

impl Grid {
    pub(super) fn turn(self) -> u32 {
        match self {
            Self::Sector(grid) | Self::Writer(grid) => grid.turn_cck(),
        }
    }

    pub(super) fn count(self) -> u32 {
        match self {
            Self::Sector(grid) | Self::Writer(grid) => grid.bit_count(),
        }
    }

    pub(super) fn off_grid_count(self) -> u32 {
        self.turn() - self.count()
    }

    pub(super) fn boundary(self, bit: u32) -> u32 {
        match self {
            Self::Sector(grid) => {
                let crossing = uniform_boundary(bit, grid.bit_count(), grid.turn_cck());
                if crossing == grid.turn_cck() {
                    0
                } else {
                    crossing
                }
            }
            Self::Writer(grid) => grid.boundary(bit),
        }
    }

    fn cells_before(self, tick: u32) -> u32 {
        match self {
            Self::Sector(grid) => {
                // The last cell crosses at INDEX and is the first crossing of this turn.
                if tick == 0 {
                    0
                } else {
                    1 + uniform_bits_at(tick - 1, grid.bit_count(), grid.turn_cck())
                }
            }
            Self::Writer(grid) => grid.cells_before(tick),
        }
    }

    pub(super) fn position(self, tick: u32) -> Result<u32, u32> {
        match self {
            Self::Sector(grid) => {
                if tick == 0 {
                    return Ok(grid.bit_count() - 1);
                }
                let count = u64::from(grid.bit_count());
                let turn = u64::from(grid.turn_cck());
                let phase = u64::from(tick) * count;
                let cells = (phase / turn) as u32;
                // The remainder is below one cell increment only at a crossing.
                if phase % turn < count {
                    Ok(cells - 1)
                } else {
                    // Count INDEX and every earlier regular crossing before this off-grid tick.
                    Err(tick - 1 - cells)
                }
            }
            Self::Writer(grid) => grid.position(tick),
        }
    }

    pub(super) fn exceptional_tick(self, bit: u32) -> u32 {
        match self {
            // Through tick t there are ceil(t * off_grid_count / turn) off-grid ticks.
            Self::Sector(_) => uniform_bits_at(bit, self.turn(), self.off_grid_count()) + 1,
            Self::Writer(grid) => grid.exceptional_tick(bit),
        }
    }

    pub(super) fn read_distance(
        self,
        tick: u32,
        data: &[u8],
        exceptions: Option<&[u8]>,
    ) -> Option<u32> {
        let turn = self.turn();
        let at = tick + 1;
        let before = self.cells_before(at);
        let first = match self {
            Self::Sector(_) => before - 1,
            Self::Writer(_) => before,
        };
        let regular = next_bit(data, first, self.count()).map(|bit| {
            let crossing = self.boundary(bit);
            if crossing == 0 {
                turn
            } else {
                crossing
            }
        });
        let exceptional = exceptions.and_then(|bytes| {
            let limit = regular.unwrap_or(turn);
            let end = limit - self.cells_before(limit);
            next_bit(bytes, at - before, end).map(|bit| self.exceptional_tick(bit))
        });
        exceptional.or(regular).map(|next| next - tick)
    }
}
