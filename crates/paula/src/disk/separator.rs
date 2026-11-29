//! Disk read timing and conversion of raw transition pulses into bytes and words.

use super::{BIT_FAST, BIT_WORD_SYNC, FAST_CELL_CCK, SLOW_CELL_CCK, WORD_BITS};
use crate::register_bits::{dskbytr, intreq};
use crate::{Paula, BIT_DSKLEN_WRITE_FLAG};
use serde::{Deserialize, Serialize, Serializer};

const BIT_MSB_SYNC: u16 = 0x0200;
const BYTE_BITS: u8 = u8::BITS as u8;

/// Shift registers and cell phase at the last disk event, or at the saved CCK.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct ReadState {
    read_phase: u8,
    read_one: bool,
    read_shift: u16,
    data_shift: u16,
    byte_bits: u8,
    word_bits: u8,
}

#[derive(Debug, Default, Deserialize)]
#[serde(from = "ReadState")]
pub(super) struct ReadSeparator {
    state: ReadState,
    /// CCKs since the last event. A new deadline spans at most eight cells.
    elapsed: u8,
    first_sample: u8,
    deadline: u8,
    mode: u16,
    sync: u16,
}

impl From<ReadState> for ReadSeparator {
    fn from(state: ReadState) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }
}

impl Clone for ReadSeparator {
    fn clone(&self) -> Self {
        Self::from(self.current())
    }
}

impl PartialEq for ReadSeparator {
    fn eq(&self, other: &Self) -> bool {
        self.current() == other.current()
    }
}

impl Eq for ReadSeparator {}

impl Serialize for ReadSeparator {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.current().serialize(serializer)
    }
}

impl ReadSeparator {
    /// No skipped sample can complete a byte or word, change WORDEQUAL or request an IRQ.
    fn current(&self) -> ReadState {
        let mut state = self.state;
        if self.elapsed != 0 {
            let position = state.read_phase + self.elapsed;
            let fast = self.mode & BIT_FAST != 0;
            state.read_phase = if fast {
                position % FAST_CELL_CCK
            } else {
                position % SLOW_CELL_CCK
            };
            if self.elapsed >= self.first_sample && self.mode & BIT_DSKLEN_WRITE_FLAG == 0 {
                let clocks = self.elapsed - self.first_sample;
                let zeros = 1 + if fast {
                    clocks / FAST_CELL_CCK
                } else {
                    clocks / SLOW_CELL_CCK
                };
                state.read_shift <<= zeros;
                if self.mode & BIT_MSB_SYNC == 0 || state.byte_bits != 0 {
                    state.data_shift <<= zeros;
                    state.byte_bits += zeros;
                    state.word_bits += zeros;
                }
            }
        }
        state
    }

    pub(super) fn clear_alignment(&mut self) {
        *self = Self::from(self.current());
        self.state.byte_bits = 0;
        self.state.word_bits = 0;
    }

    /// Find the earliest sample that can publish a result before the next byte boundary.
    fn samples_to_event(&self, mode: u16, sync: u16, word_equal: bool) -> u8 {
        if mode & BIT_DSKLEN_WRITE_FLAG != 0 {
            return BYTE_BITS;
        }
        if self.state.read_one || word_equal {
            return 1;
        }
        let limit = (BYTE_BITS - self.state.byte_bits).min(WORD_BITS - self.state.word_bits);
        // Each future sample shifts in a zero until another pulse reaches the separator.
        // A sync word ending in one cannot occur anywhere in that interval.
        if sync & 1 == 0 && (self.state.read_shift != 0 || sync == 0) {
            for bits in 1..limit {
                if self.state.read_shift << bits == sync {
                    return bits;
                }
            }
        }
        limit
    }

    fn schedule(&mut self, mode: u16, sync: u16, word_equal: bool, period: u8) {
        let samples = self.samples_to_event(mode, sync, word_equal);
        let phase = self.state.read_phase;
        let center = period / 2;
        self.first_sample = if phase < center {
            center - phase
        } else {
            period + center - phase
        };
        self.deadline = self.first_sample + (samples - 1) * period;
        self.mode = mode;
        self.sync = sync;
        self.elapsed = 0;
    }
}

impl Paula {
    pub(super) fn step_disk_read(&mut self, falling: bool) {
        let mode = (self.adkcon & (BIT_FAST | BIT_MSB_SYNC | BIT_WORD_SYNC))
            | (self.dsklen & BIT_DSKLEN_WRITE_FLAG);
        let read = &mut self.disk.read;
        let next = read.elapsed + 1;
        if next < read.deadline && !falling && mode == read.mode && self.dsksync == read.sync {
            read.elapsed = next;
            return;
        }

        read.state = read.current();
        let fast = mode & BIT_FAST != 0;
        let period = if fast { FAST_CELL_CCK } else { SLOW_CELL_CCK };
        if falling {
            read.state.read_phase = 0;
            read.state.read_one = true;
        } else {
            // A FAST change uses the old phase with the new period on this CCK.
            let next_phase = read.state.read_phase.wrapping_add(1);
            read.state.read_phase = if fast {
                next_phase % FAST_CELL_CCK
            } else {
                next_phase % SLOW_CELL_CCK
            };
            if read.state.read_phase == period / 2 && mode & BIT_DSKLEN_WRITE_FLAG == 0 {
                let bit = core::mem::take(&mut read.state.read_one);
                self.receive_disk_bit(bit);
            }
        }
        let word_equal = self.dskbytr & dskbytr::BIT_DSKBYTR_WORDEQUAL != 0;
        self.disk
            .read
            .schedule(mode, self.dsksync, word_equal, period);
    }

    fn receive_disk_bit(&mut self, bit: bool) {
        let state = &mut self.disk.read.state;
        state.read_shift = (state.read_shift << 1) | u16::from(bit);
        let matched = state.read_shift == self.dsksync;
        self.dskbytr &= !dskbytr::BIT_DSKBYTR_WORDEQUAL;
        if matched {
            self.dskbytr |= dskbytr::BIT_DSKBYTR_WORDEQUAL;
            self.disk.irq_pending |= intreq::BIT_DSKSYN;
        }

        let skip_leading_zero = self.adkcon & BIT_MSB_SYNC != 0 && state.byte_bits == 0 && !bit;
        if !skip_leading_zero {
            state.data_shift = (state.data_shift << 1) | u16::from(bit);
            state.byte_bits += 1;
            state.word_bits += 1;
            if state.byte_bits == BYTE_BITS {
                state.byte_bits = 0;
                self.dskbytr = (self.dskbytr & dskbytr::BIT_DSKBYTR_WORDEQUAL)
                    | dskbytr::BIT_DSKBYTR_DSKBYT
                    | u16::from(state.data_shift as u8);
            }
        }
        if state.word_bits == WORD_BITS {
            state.word_bits = 0;
            let word = state.data_shift;
            self.queue_disk_read_word(word);
        }
        if matched && self.adkcon & BIT_WORD_SYNC != 0 {
            self.disk.sync_wait = false;
            self.disk.read.state.byte_bits = 0;
            self.disk.read.state.word_bits = 0;
        }
    }
}
