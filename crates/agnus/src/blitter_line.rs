//! HRM chapter 6 line drawing, bus phases and coordinate updates.

use super::{eval_minterm, Blitter, BlitterPhase};
use crate::register_bits::{blitter_fields as field, bltcon};
use config::chip_ram::MASK_OCS_DMA_ADDRESS;
use serde::{Deserialize, Serialize};

const WORD_BYTES: u32 = 2;
const PHASE_READ: u8 = 0;
const PHASE_LOGIC: u8 = 1;
const PHASE_WRITE: u8 = 2;
const PHASE_ADVANCE: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LineDrawer {
    pub first_pixel_on_line: bool,
}

impl LineDrawer {
    pub fn new() -> Self {
        Self {
            first_pixel_on_line: true,
        }
    }

    pub fn reset(&mut self) {
        self.first_pixel_on_line = true;
    }

    /// Move on the major axis and, for a non-negative error, on the minor axis.
    pub fn step_pixel(
        &mut self,
        bltcon0: &mut u16,
        bltcon1: &mut u16,
        bltapt: &mut u32,
        bltamod: i16,
        bltbmod: i16,
        bltcmod: i16,
        bltcpt: &mut u32,
    ) {
        let horizontal_major = *bltcon1 & field::BIT_LINE_SUD != 0;
        let negative_error = *bltcon1 & field::BIT_LINE_SIGN != 0;
        let major_negative = *bltcon1 & field::BIT_LINE_AUL != 0;
        let minor_negative = *bltcon1 & field::BIT_LINE_SUL != 0;
        let move_x = horizontal_major || !negative_error;
        let move_y = !horizontal_major || !negative_error;
        let mut shift = (*bltcon0 >> field::BIT_SHIFT) & field::MASK_SHIFT_VALUE;
        if move_x {
            let negative = if horizontal_major {
                major_negative
            } else {
                minor_negative
            };
            if negative {
                if shift == 0 {
                    *bltcpt = bltcpt.wrapping_sub(WORD_BYTES);
                }
                shift = shift.wrapping_sub(1) & field::MASK_SHIFT_VALUE;
            } else {
                if shift == field::MASK_SHIFT_VALUE {
                    *bltcpt = bltcpt.wrapping_add(WORD_BYTES);
                }
                shift = shift.wrapping_add(1) & field::MASK_SHIFT_VALUE;
            }
        }
        if move_y {
            let negative = if horizontal_major {
                minor_negative
            } else {
                major_negative
            };
            let stride = bltcmod as i32 as u32;
            *bltcpt = if negative {
                bltcpt.wrapping_sub(stride)
            } else {
                bltcpt.wrapping_add(stride)
            };
        }
        *bltcpt &= MASK_OCS_DMA_ADDRESS;
        self.first_pixel_on_line = move_y;
        if *bltcon0 & bltcon::BIT_USEA != 0 {
            let adjustment = if negative_error { bltbmod } else { bltamod };
            *bltapt = bltapt.wrapping_add(adjustment as i32 as u32) & MASK_OCS_DMA_ADDRESS;
        }
        *bltcon1 &= !field::BIT_LINE_SIGN;
        if (*bltapt as i16) < 0 {
            *bltcon1 |= field::BIT_LINE_SIGN;
        }
        *bltcon0 = (*bltcon0 & field::MASK_CONTROL_PRESERVE) | (shift << field::BIT_SHIFT);
    }
}

impl Blitter {
    pub(super) fn line_phase(&self) -> BlitterPhase {
        match self.phase_index {
            PHASE_READ if self.bltcon0 & bltcon::BIT_USEC != 0 => BlitterPhase::FetchC,
            PHASE_WRITE if self.line_write_enabled => BlitterPhase::WriteD,
            _ => BlitterPhase::BusIdle,
        }
    }

    pub(super) fn step_line_cycle(&mut self, ram: &mut impl config::chip_ram::ChipRamAccess) {
        match self.phase_index {
            PHASE_READ => {
                if self.bltcon0 & bltcon::BIT_USEC != 0 {
                    self.bltcdat = ram.read_chip_word(self.bltcpt);
                }
            }
            PHASE_LOGIC => {
                let ash = (self.bltcon0 >> field::BIT_SHIFT) & field::MASK_SHIFT_VALUE;
                let bsh = (self.bltcon1 >> field::BIT_SHIFT) & field::MASK_SHIFT_VALUE;
                let a = (self.bltadat & self.bltafwm) >> ash;
                let b = 0u16.wrapping_sub((self.bltbdat >> bsh) & 1);
                self.dhold = eval_minterm(a, b, self.bltcdat, self.bltcon0 as u8);
                self.is_zero &= self.dhold == 0;
                self.line_write_enabled = self.bltcon0 & bltcon::BIT_USEC != 0
                    && (self.bltcon1 & field::BIT_LINE_SINGLE_DOT == 0
                        || self.line_drawer.first_pixel_on_line);
            }
            PHASE_WRITE => {
                if self.line_write_enabled {
                    ram.write_chip_word(self.bltdpt, self.dhold);
                }
            }
            PHASE_ADVANCE => {
                self.line_drawer.step_pixel(
                    &mut self.bltcon0,
                    &mut self.bltcon1,
                    &mut self.bltapt,
                    self.bltamod,
                    self.bltbmod,
                    self.bltcmod,
                    &mut self.bltcpt,
                );
                self.bltdpt = self.bltcpt;
                let bsh =
                    (self.bltcon1 >> field::BIT_SHIFT).wrapping_sub(1) & field::MASK_SHIFT_VALUE;
                self.bltcon1 =
                    (self.bltcon1 & field::MASK_CONTROL_PRESERVE) | (bsh << field::BIT_SHIFT);
                self.line_pixels_left = self.line_pixels_left.wrapping_sub(1);
                if self.line_pixels_left == 0 {
                    self.finish_blit();
                }
            }
            _ => {}
        }
        self.phase_index = if self.phase_index >= PHASE_ADVANCE {
            PHASE_READ
        } else {
            self.phase_index + 1
        };
    }
}
