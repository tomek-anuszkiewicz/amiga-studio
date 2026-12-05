use super::{get, put, TestChipRam, Transfer};
use agnus::blitter::Blitter;

pub(super) const LINE_RAM_BYTES: usize = 0x10000;
const ROW_BYTES: i32 = 64;
const MAJOR_DISTANCE: i16 = 448;
const MINOR_DISTANCE: i16 = 192;
pub(super) const LINE_PIXELS: usize = MAJOR_DISTANCE as usize + 1;

#[derive(Clone, Copy)]
pub(super) struct Line {
    start: (i32, i32),
    major: (i32, i32),
    minor: (i32, i32),
    octant: u16,
}

impl Line {
    pub(super) const DOWN_RIGHT: Self = Self {
        start: (13, 21),
        major: (1, 0),
        minor: (0, 1),
        octant: 4,
    };

    pub(super) const UP_LEFT: Self = Self {
        start: (391, 473),
        major: (0, -1),
        minor: (-1, 0),
        octant: 3,
    };

    pub(super) fn configure(self, initial_ram: &mut TestChipRam) -> (Blitter, Vec<u8>) {
        // Make every selected pixel observably change, keeping the other bits.
        for index in 0..LINE_PIXELS {
            let (address, bit) = self.word_and_bit(index);
            let word = get(initial_ram, address);
            put(initial_ram, address, word & !bit);
        }
        let mut expected_ram = initial_ram.to_vec();
        self.visit_writes(&mut expected_ram, |_, _, _| {});

        let (x, _) = self.start;
        let (address, _) = self.word_and_bit(0);
        let mut blitter = Blitter::new();
        blitter.bltcon0 = 0x0bca | (((x % 16) as u16) << 12);
        // Width two, solid texture, and an initially negative error.
        blitter.bltcon1 = 0x0041 | (self.octant << 2);
        blitter.bltafwm = 0xffff;
        blitter.bltalwm = 0xffff;
        blitter.bltadat = 0x8000;
        blitter.write_bltbdat(0xffff);
        blitter.bltapt = u32::from((4 * MINOR_DISTANCE - 2 * MAJOR_DISTANCE) as u16);
        blitter.bltamod = 4 * (MINOR_DISTANCE - MAJOR_DISTANCE);
        blitter.bltbmod = 4 * MINOR_DISTANCE;
        blitter.bltcmod = ROW_BYTES as i16;
        blitter.bltdmod = ROW_BYTES as i16;
        blitter.bltcpt = address;
        blitter.bltdpt = address;
        blitter.set_dma_enabled(true);
        blitter.trigger_blit(((LINE_PIXELS << 6) | 2) as u16);
        (blitter, expected_ram)
    }

    pub(super) fn expected_transfers(self, initial_ram: &[u8]) -> Vec<Transfer> {
        let mut transfers = Vec::with_capacity(2 * LINE_PIXELS);
        let mut ram = initial_ram.to_vec();
        self.visit_writes(&mut ram, |address, before, after| {
            transfers.push(Transfer::Read(address, before));
            transfers.push(Transfer::Write(address, after));
        });
        transfers
    }

    pub(super) fn expected_transfer_ccks() -> impl Iterator<Item = usize> {
        (0..LINE_PIXELS).flat_map(|index| [4 * index + 2, 4 * index + 4])
    }

    pub(super) fn validate_end(self, blitter: &Blitter) -> Result<(), String> {
        let (address, _) = self.word_and_bit(LINE_PIXELS);
        let (x, _) = self.point(LINE_PIXELS);
        if (blitter.bltcpt, blitter.bltdpt, blitter.bltcon0 >> 12)
            != (address, address, (x % 16) as u16)
            || blitter.line_pixels_left != 0
        {
            return Err(format!(
                "Blitter line end state: C {:#06x}, D {:#06x}, shift {}, pixels left {}",
                blitter.bltcpt,
                blitter.bltdpt,
                blitter.bltcon0 >> 12,
                blitter.line_pixels_left
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn last_write(self) -> u32 {
        self.word_and_bit(LINE_PIXELS - 1).0
    }

    fn visit_writes(self, ram: &mut [u8], mut visit: impl FnMut(u32, u16, u16)) {
        for index in 0..LINE_PIXELS {
            let (address, bit) = self.word_and_bit(index);
            let before = get(ram, address);
            let after = before | bit;
            put(ram, address, after);
            visit(address, before, after);
        }
    }

    fn word_and_bit(self, index: usize) -> (u32, u16) {
        let (x, y) = self.point(index);
        ((y * ROW_BYTES + 2 * (x / 16)) as u32, 0x8000 >> (x % 16))
    }

    fn point(self, index: usize) -> (i32, i32) {
        let major_steps = index as i32;
        // The ideal slope is 3/7. Round each coordinate independently, with
        // no half-pixel ties and no recurrence from the previous point.
        let minor_steps = (3 * major_steps + 3) / 7;
        (
            self.start.0 + self.major.0 * major_steps + self.minor.0 * minor_steps,
            self.start.1 + self.major.1 * major_steps + self.minor.1 * minor_steps,
        )
    }
}
