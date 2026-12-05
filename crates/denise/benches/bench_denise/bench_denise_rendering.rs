use denise::frame_builder::{FRAME_BUFFER_CAPACITY, MAX_FRAME_WIDTH, OPAQUE_BLACK};
use denise::{Denise, DeniseModel};

use super::bench_denise_work::{verify_row, Work};

const LINES: usize = 64;
const LINE_CCKS: u16 = 227;
const FIRST_LINE: u16 = 28;
const FIRST_WORD_CCK: u16 = 60;
const WORD_INTERVAL: u16 = 16;
const WORDS_PER_SPAN: usize = 6;
const FIRST_WORD_X: usize = 50;
const FRONT_SPRITE_CCK: u16 = 65;
const FRONT_SPRITE_X: usize = 66;
const COLLISION_FRONT_CCK: u16 = 76;
const COLLISION_FRONT_X: usize = 110;
const COLLISION_BACK_CCK: u16 = 85;
const COLLISION_BACK_X: usize = 146;
const SEPARATE_SPRITE_CCK: u16 = 80;
const SEPARATE_SPRITE_X: usize = 126;
const BLANK_SPRITE_CCK: u16 = 24;
const BORDER: u16 = 0x124;
const PALETTE: [u16; 32] = [
    BORDER, 0xf00, 0x0f0, 0x00f, 0x024, 0xf97, 0x046, 0x057, 0x068, 0x0ff, 0x08a, 0x09b, 0x0ac,
    0x0bd, 0x0ce, 0x0df, 0x100, 0xff0, 0xf0f, 0xa43, 0x144, 0x840, 0xabc, 0x246, 0x188, 0x369,
    0x19a, 0x876, 0x1bc, 0xfed, 0x1de, 0xcd5,
];

const NORMAL_WORDS: [u16; 2] = [0xa5c3, 0x6965];
const DUAL_WORDS: [u16; 2] = [0xaaaa, 0x6666];
const HAM_WORDS: [u16; 6] = [0xaaaa, 0x6666, 0x9999, 0, 0x5555, 0x3333];
const HALF_BRITE_WORDS: [u16; 6] = [0xffff, 0, 0xffff, 0, 0, 0x6666];
const BLANK_WORDS: [u16; 2] = [0x96a5, 0x8001];

const FRONT_CODES: [usize; 16] = [1, 2, 0, 3, 0, 1, 2, 0, 3, 1, 0, 2, 3, 0, 1, 2];
const BACK_CODES: [usize; 16] = [2, 0, 0, 1, 3, 2, 0, 3, 1, 0, 2, 3, 0, 1, 3, 2];
const FRONT_WORDS: [u16; 2] = [0x94ca, 0x5299];
const BACK_WORDS: [u16; 2] = [0x1996, 0x8d33];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lores,
    Hires,
    CollisionSeparated,
    CollisionOverlap,
    DualPlayfield,
    Ham,
    ExtraHalfBrite,
    Blank,
    SpritesSeparated,
    SpritesAttached,
}

impl Case {
    pub(super) const ALL: [Self; 10] = [
        Self::Lores,
        Self::Hires,
        Self::CollisionSeparated,
        Self::CollisionOverlap,
        Self::DualPlayfield,
        Self::Ham,
        Self::ExtraHalfBrite,
        Self::Blank,
        Self::SpritesSeparated,
        Self::SpritesAttached,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Lores => "DEN-01-lores",
            Self::Hires => "DEN-01-hires",
            Self::CollisionSeparated => "DEN-02-separated",
            Self::CollisionOverlap => "DEN-02-overlap",
            Self::DualPlayfield => "DEN-03-dual-playfield",
            Self::Ham => "DEN-03-ham",
            Self::ExtraHalfBrite => "DEN-03-ehb",
            Self::Blank => "DEN-03-blank",
            Self::SpritesSeparated => "DEN-04-separated",
            Self::SpritesAttached => "DEN-04-attached",
        }
    }

    pub(super) fn fixture_id(self) -> &'static str {
        "pal-ocs-64-lines-v1"
    }

    pub(super) fn expected_work(self) -> Work {
        let output_samples = if self == Self::Blank {
            0
        } else {
            LINES * MAX_FRAME_WIDTH
        };
        let (words_per_line, active_channels) = match self {
            Self::Lores | Self::Hires | Self::DualPlayfield => (12, 0),
            Self::Ham | Self::ExtraHalfBrite => (36, 0),
            Self::CollisionSeparated | Self::CollisionOverlap => (1, 2),
            Self::Blank => (2, 2),
            Self::SpritesSeparated | Self::SpritesAttached => (5, 2),
        };
        Work {
            units: LINES,
            lines: LINES,
            ccks: LINES * usize::from(LINE_CCKS) + 2,
            bitplane_words: LINES * words_per_line,
            active_channels,
            output_samples,
            stored_samples: output_samples * 2,
            ..Work::default()
        }
    }

    pub(super) fn prepare(self) -> Trial {
        let mut denise = Denise::new(DeniseModel::Ocs8362);
        denise.sync.synchronized = true;
        denise.sync.vpos = FIRST_LINE - 1;
        denise.diwstrt = 2;
        denise.diwstop = 0x00ff;
        denise.color = PALETTE;
        denise.bplcon0 = match self {
            Self::Lores | Self::CollisionSeparated | Self::CollisionOverlap => 0x2000,
            Self::Hires => 0xa000,
            Self::DualPlayfield => 0x2400,
            Self::Ham => 0x6800,
            Self::ExtraHalfBrite => 0x6000,
            Self::Blank => 0x2000,
            Self::SpritesSeparated | Self::SpritesAttached => 0x1000,
        }
        .into();
        match self {
            Self::DualPlayfield => denise.bplcon2 = 0x0040,
            Self::CollisionSeparated | Self::CollisionOverlap => {
                // Require a set bit in the first plane of each collision group.
                // Enable collisions for sprite 3, which falls behind playfield 1.
                denise.clxcon = 0x20c3.into();
                denise.bplcon2 = 1 << 3;
                let (front, back) = if self == Self::CollisionOverlap {
                    (FRONT_SPRITE_CCK, FRONT_SPRITE_CCK)
                } else {
                    (COLLISION_FRONT_CCK, COLLISION_BACK_CCK)
                };
                sprite(&mut denise, 0, front, false, [0xa55a, 0]);
                sprite(&mut denise, 3, back, false, [0xf0f0, 0]);
            }
            Self::Blank => {
                sprite(&mut denise, 0, BLANK_SPRITE_CCK, false, [0xffa5, 0]);
                sprite(&mut denise, 2, BLANK_SPRITE_CCK, false, [0x87a9, 0]);
            }
            Self::SpritesSeparated | Self::SpritesAttached => {
                denise.bplcon2 = 4 << 3;
                sprite(&mut denise, 0, FRONT_SPRITE_CCK, false, FRONT_WORDS);
                if self == Self::SpritesAttached {
                    sprite(&mut denise, 1, FRONT_SPRITE_CCK, true, BACK_WORDS);
                } else {
                    sprite(&mut denise, 3, SEPARATE_SPRITE_CCK, false, BACK_WORDS);
                }
            }
            _ => {}
        }
        Trial {
            case: self,
            denise,
            ccks: 0,
            lines: 0,
            committed_words: 0,
            collisions: [Collision::default(); LINES],
            blank_shifters: [[0; 2]; LINES],
            blank_sprite_bits: [[0; 2]; LINES],
        }
    }
}

fn sprite(denise: &mut Denise, channel: usize, cck: u16, attached: bool, words: [u16; 2]) {
    denise.sprites.write_pos(channel, cck);
    denise
        .sprites
        .write_ctl(channel, if attached { 0x80 } else { 0 });
    denise.sprites.write_datb(channel, words[1]);
    denise.sprites.write_data(channel, words[0]);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Collision {
    before: u16,
    first: u16,
    read: u16,
    cleared: u16,
}

pub struct Trial {
    case: Case,
    denise: Denise,
    ccks: usize,
    lines: usize,
    committed_words: usize,
    collisions: [Collision; LINES],
    blank_shifters: [[u16; 2]; LINES],
    blank_sprite_bits: [[u8; 2]; LINES],
}

impl Trial {
    pub(super) fn run(&mut self) -> Result<(), String> {
        for line in 0..LINES {
            self.strobe_line();
            match self.case {
                Case::Lores | Case::Hires => self.word_span(&NORMAL_WORDS)?,
                Case::DualPlayfield => self.word_span(&DUAL_WORDS)?,
                Case::Ham => self.word_span(&HAM_WORDS)?,
                Case::ExtraHalfBrite => self.word_span(&HALF_BRITE_WORDS)?,
                Case::CollisionSeparated | Case::CollisionOverlap => {
                    self.clock_to(FIRST_WORD_CCK);
                    self.load_word(&[0xffff])?;
                    self.clock_to(FRONT_SPRITE_CCK);
                    self.collisions[line].before = self.denise.clxdat_debug();
                    self.clock_to(FRONT_SPRITE_CCK + 1);
                    self.collisions[line].first = self.denise.clxdat_debug();
                }
                Case::Blank => {
                    self.clock_to(BLANK_SPRITE_CCK - 1);
                    self.load_word(&BLANK_WORDS)?;
                    self.collisions[line].before = self.denise.clxdat_debug();
                    self.clock_to(BLANK_SPRITE_CCK + 1);
                    let [first, second, ..] = self.denise.shifters;
                    self.blank_shifters[line] = [first, second];
                    let channels = self.denise.sprites.channels();
                    self.blank_sprite_bits[line] =
                        [channels[0].pixel_counter, channels[2].pixel_counter];
                    self.collisions[line].first = self.denise.clxdat_debug();
                }
                Case::SpritesSeparated | Case::SpritesAttached => {
                    // Keep the playfield opaque underneath both 16-pixel spans.
                    for cck in (FIRST_WORD_CCK..=92).step_by(8) {
                        self.clock_to(cck);
                        self.load_word(&[0xffff])?;
                    }
                }
            }
            self.clock_to(LINE_CCKS);
            self.collisions[line].read = self.denise.read_clxdat();
            self.collisions[line].cleared = self.denise.clxdat_debug();
            self.lines += 1;
        }
        // The last eight hires samples occupy the first two CCKs after the strobe.
        self.strobe_line();
        self.clock_to(2);
        Ok(())
    }

    fn strobe_line(&mut self) {
        if self.case == Case::Blank {
            self.denise.strobe_strvbl();
        } else {
            self.denise.strobe_strhor();
        }
    }

    fn clock_to(&mut self, hpos: u16) {
        let clocks = self.denise.sync.hpos..hpos;
        self.ccks += clocks.len();
        for _ in clocks {
            self.denise.step_cck();
        }
    }

    fn load_word(&mut self, words: &[u16]) -> Result<(), String> {
        for (plane, &word) in words.iter().enumerate().rev() {
            if !self.denise.set_bpldat(plane, word) {
                return Err(format!("bitplane {} rejected a data word", plane + 1));
            }
        }
        self.committed_words += self.denise.step_cck().len();
        self.ccks += 1;
        Ok(())
    }

    fn word_span(&mut self, words: &[u16]) -> Result<(), String> {
        for word_cck in (FIRST_WORD_CCK..)
            .step_by(usize::from(WORD_INTERVAL))
            .take(WORDS_PER_SPAN)
        {
            self.clock_to(word_cck);
            self.load_word(words)?;
        }
        Ok(())
    }

    pub(super) fn verify(&self) -> Result<Work, String> {
        if (self.denise.sync.hpos, usize::from(self.denise.sync.vpos))
            != (2, usize::from(FIRST_LINE) + LINES)
        {
            return Err(format!(
                "unexpected final receiver position: {:?}",
                self.denise.sync
            ));
        }
        if self.denise.shifters != [0; 6] {
            return Err(format!(
                "unconsumed bitplane words: {:?}",
                self.denise.shifters
            ));
        }
        let collision = match self.case {
            Case::CollisionSeparated => Some(0),
            Case::CollisionOverlap => Some(0x0206),
            Case::Blank => Some(0x0200),
            _ => None,
        };
        if let Some(bits) = collision {
            let expected = Collision {
                before: 0,
                first: bits,
                read: bits,
                cleared: 0,
            };
            for (line, actual) in self.collisions.iter().enumerate() {
                if *actual != expected {
                    return Err(format!(
                        "line {line} collision: expected {expected:x?}, got {actual:x?}"
                    ));
                }
            }
        }
        if self.case == Case::Blank {
            for line in 0..LINES {
                if self.blank_shifters[line] != [0x5a94, 0x0004]
                    || self.blank_sprite_bits[line] != [14; 2]
                {
                    return Err(format!(
                        "line {line} serializers did not advance during blanking"
                    ));
                }
            }
        }

        let expected = expected_row(self.case);
        let frame = self.denise.frame_builder.frame_buffer();
        if frame.len() != FRAME_BUFFER_CAPACITY {
            return Err(format!("unexpected raster length {}", frame.len()));
        }
        let mut stored_samples = 0;
        let blank_row = [OPAQUE_BLACK; MAX_FRAME_WIDTH];
        for (row, pixels) in frame.chunks_exact(MAX_FRAME_WIDTH).enumerate() {
            if row < self.lines * 2 && self.case != Case::Blank {
                verify_row(row, pixels, &expected)?;
                stored_samples += pixels.len();
            } else {
                verify_row(row, pixels, &blank_row)?;
            }
        }
        let active_channels = self
            .denise
            .sprites
            .channels()
            .into_iter()
            .filter(|channel| channel.is_armed)
            .count();
        Ok(Work {
            units: self.lines,
            lines: self.lines,
            ccks: self.ccks,
            bitplane_words: self.committed_words,
            active_channels,
            output_samples: stored_samples / 2,
            stored_samples,
            ..Work::default()
        })
    }
}

fn argb(rgb: u16) -> u32 {
    let rgb = u32::from(rgb);
    0xff00_0000 | ((rgb >> 8) * 17 << 16) | (((rgb >> 4) & 0xf) * 17 << 8) | (rgb & 0xf) * 17
}

fn expected_row(case: Case) -> [u32; MAX_FRAME_WIDTH] {
    let mut row = [argb(BORDER); MAX_FRAME_WIDTH];
    match case {
        Case::Lores | Case::Hires => {
            let stride = if case == Case::Lores { 2 } else { 1 };
            let colors = [1, 2, 3, 0, 2, 1, 0, 3, 1, 3, 2, 0, 0, 2, 1, 3];
            paint_words(&mut row, colors.map(|index| PALETTE[index]), stride);
        }
        Case::DualPlayfield => paint_words(&mut row, [0xf00, 0x0ff, 0x0ff, BORDER], 2),
        Case::Ham => paint_words(&mut row, [0xf97, 0xf92, 0x392, 0x342], 2),
        Case::ExtraHalfBrite => paint_words(&mut row, [0xf97, 0x743, 0x743, 0xf97], 2),
        Case::CollisionSeparated | Case::CollisionOverlap => {
            let playfield = FIRST_WORD_X..FIRST_WORD_X + 32;
            row[playfield.clone()].fill(argb(PALETTE[1]));
            let (front_x, back_x) = if case == Case::CollisionOverlap {
                (FRONT_SPRITE_X, FRONT_SPRITE_X)
            } else {
                (COLLISION_FRONT_X, COLLISION_BACK_X)
            };
            for pixel in [0, 1, 2, 3, 8, 9, 10, 11] {
                let x = back_x + 2 * pixel;
                if !playfield.contains(&x) {
                    row[x..x + 2].fill(argb(PALETTE[21]));
                }
            }
            for pixel in [0, 2, 5, 7, 9, 11, 12, 14] {
                let x = front_x + 2 * pixel;
                row[x..x + 2].fill(argb(PALETTE[17]));
            }
        }
        Case::SpritesSeparated | Case::SpritesAttached => {
            row[FIRST_WORD_X..FIRST_WORD_X + 5 * 32].fill(argb(PALETTE[1]));
            if case == Case::SpritesAttached {
                for (pixel, (low, high)) in FRONT_CODES.into_iter().zip(BACK_CODES).enumerate() {
                    paint_sprite_pixel(&mut row, FRONT_SPRITE_X, pixel, 16, low + 4 * high);
                }
            } else {
                for (pixel, (front, back)) in FRONT_CODES.into_iter().zip(BACK_CODES).enumerate() {
                    paint_sprite_pixel(&mut row, FRONT_SPRITE_X, pixel, 16, front);
                    paint_sprite_pixel(&mut row, SEPARATE_SPRITE_X, pixel, 20, back);
                }
            }
        }
        Case::Blank => row.fill(OPAQUE_BLACK),
    }
    row
}

fn paint_words<const N: usize>(row: &mut [u32], colors: [u16; N], stride: usize) {
    for word in 0..WORDS_PER_SPAN {
        let x = FIRST_WORD_X + word * usize::from(WORD_INTERVAL) * 4;
        for pixel in 0..16 {
            let sample = x + pixel * stride;
            row[sample..sample + stride].fill(argb(colors[pixel % N]));
        }
    }
}

fn paint_sprite_pixel(row: &mut [u32], start: usize, pixel: usize, group: usize, code: usize) {
    if code != 0 {
        let x = start + 2 * pixel;
        row[x..x + 2].fill(argb(PALETTE[group + code]));
    }
}

#[test]
fn a_missing_collision_bit_fails_even_with_a_complete_rendered_raster() {
    let case = Case::CollisionOverlap;
    let mut trial = case.prepare();
    trial.run().unwrap();
    assert_eq!(trial.verify().unwrap(), case.expected_work());
    trial.collisions[0].first &= !0x0200;
    trial.collisions[0].read &= !0x0200;
    let error = trial.verify().unwrap_err();
    assert!(error.starts_with("line 0 collision:"), "{error}");
}
