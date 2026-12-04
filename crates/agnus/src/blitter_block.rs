//! Block transfers, bus phases and the destination pipeline from HRM chapter 6.

use super::{apply_fill, Blitter, BlitterPhase};
use crate::register_bits::{blitter_fields as field, bltcon};
use config::chip_ram;
use serde::{Deserialize, Serialize};

const WORD_BYTES: u32 = 2;
const MAX_WORD_PHASES: usize = 4;
const CHANNEL_COMBINATIONS: usize = 16;
const BIT_CHANNEL_SHIFT: u32 = bltcon::BIT_USED.trailing_zeros();
const MASK_CHANNELS: u16 =
    bltcon::BIT_USEA | bltcon::BIT_USEB | bltcon::BIT_USEC | bltcon::BIT_USED;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PendingBlitWord {
    data: u16,
    last_in_row: bool,
}

// HRM Table 6-2, indexed by the contiguous A/B/C/D enables in BLTCON0.
const WORD_PHASES: [[([BlitterPhase; MAX_WORD_PHASES], u8); CHANNEL_COMBINATIONS]; 2] = {
    use BlitterPhase::{BusIdle as I, FetchA as A, FetchB as B, FetchC as C, WriteD as D};
    let normal = [
        ([I, I, I, I], 2),
        ([I, D, I, I], 2),
        ([I, C, I, I], 2),
        ([I, C, D, I], 3),
        ([I, B, I, I], 3),
        ([I, B, D, I], 3),
        ([I, B, C, I], 3),
        ([I, B, C, D], 4),
        ([A, I, I, I], 2),
        ([A, D, I, I], 2),
        ([A, C, I, I], 2),
        ([A, C, D, I], 3),
        ([A, B, I, I], 3),
        ([A, B, D, I], 3),
        ([A, B, C, I], 3),
        ([A, B, C, D], 4),
    ];
    let mut fill = normal;
    let mut channel = 0;
    while channel < CHANNEL_COMBINATIONS {
        let enables = (channel as u16) << BIT_CHANNEL_SHIFT;
        if enables & bltcon::BIT_USED != 0 && enables & bltcon::BIT_USEC == 0 {
            // Unused entries already contain BusIdle; fill adds one such phase.
            fill[channel].1 += 1;
        }
        channel += 1;
    }
    [normal, fill]
};

/// Table 6-2. Empty phases advance locally without reserving the memory bus.
#[inline]
fn word_phases(bltcon0: u16, bltcon1: u16) -> ([BlitterPhase; MAX_WORD_PHASES], u8) {
    let channels = usize::from((bltcon0 & MASK_CHANNELS) >> BIT_CHANNEL_SHIFT);
    WORD_PHASES[usize::from(bltcon1 & field::MASK_FILL != 0)][channels]
}

/// Shifting continues across word and row boundaries, in the selected direction.
fn barrel_shift(current: u16, previous: u16, shift: u16, descending: bool) -> u16 {
    if descending {
        ((u32::from(current) << shift) | (u32::from(previous) >> (16 - shift))) as u16
    } else {
        (((u32::from(previous) << 16) | u32::from(current)) >> shift) as u16
    }
}

/// Select C, then B, then A branches of the eight-bit truth table.
pub fn eval_minterm(a: u16, b: u16, c: u16, minterm: u8) -> u16 {
    let mut c_terms = [0u16; 4];
    for (pair, term) in c_terms.iter_mut().enumerate() {
        let low = 0u16.wrapping_sub(u16::from((minterm >> (pair * 2)) & 1));
        let high = 0u16.wrapping_sub(u16::from((minterm >> (pair * 2 + 1)) & 1));
        *term = (c & high) | (!c & low);
    }
    let a_low = (b & c_terms[1]) | (!b & c_terms[0]);
    let a_high = (b & c_terms[3]) | (!b & c_terms[2]);
    (a & a_high) | (!a & a_low)
}

impl Blitter {
    pub(super) fn block_phase(&self) -> BlitterPhase {
        if self.draining {
            return if self.pending_word.is_some() {
                BlitterPhase::WriteD
            } else {
                BlitterPhase::BusIdle
            };
        }
        let (phases, count) = word_phases(self.bltcon0, self.bltcon1);
        let phase = phases[usize::from(self.phase_index.min(count - 1))];
        if phase == BlitterPhase::WriteD && self.pending_word.is_none() {
            BlitterPhase::BusIdle
        } else {
            phase
        }
    }

    /// HRM 6: the write loads B's shifted holding value using current controls.
    pub fn write_bltbdat(&mut self, word: u16) {
        self.bltbdat = word;
        let shift = (self.bltcon1 >> field::BIT_SHIFT) & field::MASK_SHIFT_VALUE;
        self.bhold = barrel_shift(word, self.bold, shift, self.bltcon1 & bltcon::BIT_DESC != 0);
        self.bold = word;
    }

    pub(super) fn step_block_cycle(
        &mut self,
        ram: &mut impl config::chip_ram::ChipRamAccess,
        phase: BlitterPhase,
    ) {
        match phase {
            BlitterPhase::FetchA => {
                self.bltadat = ram.read_chip_word(self.bltapt);
                self.bltapt = self.advance_pointer(self.bltapt, WORD_BYTES);
            }
            BlitterPhase::FetchB => {
                self.write_bltbdat(ram.read_chip_word(self.bltbpt));
                self.bltbpt = self.advance_pointer(self.bltbpt, WORD_BYTES);
            }
            BlitterPhase::FetchC => {
                self.bltcdat = ram.read_chip_word(self.bltcpt);
                self.bltcpt = self.advance_pointer(self.bltcpt, WORD_BYTES);
            }
            BlitterPhase::WriteD => self.write_pending_word(ram),
            _ => {}
        }
        if self.draining {
            self.finish_blit();
            return;
        }
        let (_, count) = word_phases(self.bltcon0, self.bltcon1);
        self.phase_index = self.phase_index.wrapping_add(1);
        if self.phase_index >= count {
            self.phase_index = 0;
            self.complete_block_word();
        }
    }

    fn complete_block_word(&mut self) {
        let last_in_row = self.cur_col + 1 >= self.total_cols;
        let mut a = self.bltadat;
        if self.cur_col == 0 {
            a &= self.bltafwm;
        }
        if last_in_row {
            a &= self.bltalwm;
        }
        let shifted_a = barrel_shift(
            a,
            self.aold,
            (self.bltcon0 >> field::BIT_SHIFT) & field::MASK_SHIFT_VALUE,
            self.bltcon1 & bltcon::BIT_DESC != 0,
        );
        self.aold = a;
        let mut result = eval_minterm(shifted_a, self.bhold, self.bltcdat, self.bltcon0 as u8);
        if self.bltcon1 & field::MASK_FILL != 0 {
            result = apply_fill(
                result,
                &mut self.fill_carry,
                self.bltcon1 & bltcon::BIT_EFE != 0,
            );
        }
        self.dhold = result;
        self.is_zero &= result == 0;
        if self.bltcon0 & bltcon::BIT_USED != 0 {
            self.pending_word = Some(PendingBlitWord {
                data: result,
                last_in_row,
            });
        }
        self.cur_col = self.cur_col.wrapping_add(1);
        if last_in_row {
            self.cur_col = 0;
            self.cur_row = self.cur_row.wrapping_add(1);
            self.apply_source_modulos();
            self.fill_carry = self.bltcon1 & field::BIT_FILL_CARRY_IN != 0;
        }
        if self.cur_row >= self.total_rows {
            if self.pending_word.is_some() {
                self.draining = true;
            } else {
                self.finish_blit();
            }
        }
    }

    fn write_pending_word(&mut self, ram: &mut impl config::chip_ram::ChipRamAccess) {
        if let Some(word) = self.pending_word {
            ram.write_chip_word(self.bltdpt, word.data);
            self.pending_word = None;
            self.bltdpt = self.advance_pointer(self.bltdpt, WORD_BYTES);
            if word.last_in_row {
                self.bltdpt = self.advance_pointer(self.bltdpt, self.bltdmod as i32 as u32);
            }
        }
    }

    fn apply_source_modulos(&mut self) {
        if self.bltcon0 & bltcon::BIT_USEA != 0 {
            self.bltapt = self.advance_pointer(self.bltapt, self.bltamod as i32 as u32);
        }
        if self.bltcon0 & bltcon::BIT_USEB != 0 {
            self.bltbpt = self.advance_pointer(self.bltbpt, self.bltbmod as i32 as u32);
        }
        if self.bltcon0 & bltcon::BIT_USEC != 0 {
            self.bltcpt = self.advance_pointer(self.bltcpt, self.bltcmod as i32 as u32);
        }
    }

    fn advance_pointer(&self, pointer: u32, amount: u32) -> u32 {
        let next = if self.bltcon1 & bltcon::BIT_DESC != 0 {
            pointer.wrapping_sub(amount)
        } else {
            pointer.wrapping_add(amount)
        };
        next & chip_ram::MASK_OCS_DMA_ADDRESS
    }
}
