use agnus::dma::DmaChannel;
use agnus::{Agnus, AgnusModel};
use serde_json::json;

use super::{make_ram, measure, require, step, Options, Report, Workload, PAL_LINE_CCKS};

const DISPLAY_BASES: [u32; 2] = [0x1000, 0x4000];
const MODULOS: [i16; 2] = [6, -4];
const DISPLAY_LINES: u16 = 2;
const MAX_WORDS: usize = 40;

#[derive(Default)]
struct DisplayRow {
    plane: [PlaneRow; 2],
}

struct PlaneRow {
    words: [u16; MAX_WORDS],
    count: usize,
    last_slot: u16,
    end_pointer: u32,
}

impl Default for PlaneRow {
    fn default() -> Self {
        Self {
            words: [0; MAX_WORDS],
            count: 0,
            last_slot: 0,
            end_pointer: 0,
        }
    }
}

fn display_word(plane: usize, offset: usize) -> u16 {
    ((plane as u16 + 1) << 12) | offset as u16
}

pub(super) fn bitplane(options: &Options, hires: bool) -> Result<Report, String> {
    let (id, fixture, control, ddf_start, words, last_slots) = if hires {
        (
            "AGN-02-hires",
            "workbench-hires-two-plane-rows-v1",
            0xa302,
            0x3c,
            40,
            [0xdb, 0xd9],
        )
    } else {
        (
            "AGN-02-lores",
            "kickstart-lores-two-plane-rows-v1",
            0x2302,
            0x38,
            20,
            [0xd7, 0xd3],
        )
    };
    let ccks = PAL_LINE_CCKS * DISPLAY_LINES;
    let expected_work = json!({
        "units": DISPLAY_LINES, "ccks": ccks, "words": 4 * words, "words_per_plane_row": words,
    });
    let mut ram = make_ram();
    for (plane, base) in DISPLAY_BASES.into_iter().enumerate() {
        for offset in 0..3 * words {
            ram.write_chip_word_debug(base + 2 * offset as u32, display_word(plane, offset));
        }
    }

    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "two_plane_row",
            expected: expected_work,
        },
        || {
            let mut agnus = Agnus::new(AgnusModel::OcsPal8371);
            agnus.dma.write_dmacon(0x8300);
            agnus.dma.set_bplcon0(control);
            agnus.dma.set_ddfstrt(ddf_start);
            agnus.dma.set_ddfstop(0xd0);
            agnus.dma.set_vstart(100);
            agnus.dma.set_vstop(102);
            [agnus.bpl1mod, agnus.bpl2mod] = MODULOS;
            agnus.bplpt[..2].copy_from_slice(&DISPLAY_BASES);
            agnus.vpos = 99;
            agnus.hpos = 226;
            Ok((agnus, [DisplayRow::default(), DisplayRow::default()]))
        },
        |(agnus, rows)| {
            let mut delivered = 0;
            for row in rows {
                for _ in 0..PAL_LINE_CCKS {
                    step(agnus, &mut ram);
                    if let Some((plane, value)) = agnus.poll_bpl_dma() {
                        delivered += 1;
                        if let Some(plane) = row.plane.get_mut(usize::from(plane)) {
                            if let Some(word) = plane.words.get_mut(plane.count) {
                                *word = value;
                            }
                            plane.count += 1;
                            plane.last_slot = agnus.hpos;
                        }
                    }
                }
                for (plane, pointer) in row.plane.iter_mut().zip(agnus.bplpt) {
                    plane.end_pointer = pointer;
                }
            }
            Ok(delivered)
        },
        |(agnus, rows), delivered| {
            require(
                (agnus.vpos, agnus.hpos) == (101, 226) && *delivered == 4 * words,
                || {
                    format!(
                        "Expected two display rows, got {delivered} words and beam at ({}, {})",
                        agnus.vpos, agnus.hpos
                    )
                },
            )?;
            require(agnus.bplpt[2..] == [0; 4], || {
                String::from("An inactive plane advanced its pointer")
            })?;
            for (row_index, row) in rows.iter().enumerate() {
                for (plane_index, plane) in row.plane.iter().enumerate() {
                    let stride = (2 * words) as i32 + i32::from(MODULOS[plane_index]);
                    let base = DISPLAY_BASES[plane_index];
                    let row_start = base + (row_index as i32 * stride) as u32;
                    let row_end = row_start + stride as u32;
                    require(
                        plane.count == words
                            && plane.last_slot == last_slots[plane_index]
                            && plane.end_pointer == row_end,
                        || {
                            format!("Row {row_index} plane {plane_index} delivered {} words through slot {:#04x} and ended at pointer {:#06x}",
                            plane.count, plane.last_slot, plane.end_pointer)
                        },
                    )?;
                    for (word_index, &actual) in plane.words[..words].iter().enumerate() {
                        let address = row_start + 2 * word_index as u32;
                        let expected = display_word(plane_index, ((address - base) / 2) as usize);
                        require(actual == expected, || {
                            format!("Row {row_index} plane {plane_index} address {address:#06x} delivered {actual:#06x} instead of {expected:#06x}")
                        })?;
                    }
                }
            }
            Ok(json!({
                "units": DISPLAY_LINES, "ccks": ccks, "words": delivered, "words_per_plane_row": words,
            }))
        },
    )
}

const SPRITE_LINES: u16 = 6;
const SPRITE_BASE: u32 = 0x2000;
const SPRITE_COUNT: usize = 8;
const SPRITE_WORDS: usize = 63;
const OVERLAP_PLANE_WORDS: [u16; 2] = [0x5599, 0x9aca];

fn sprite_base(sprite: usize) -> u32 {
    SPRITE_BASE + sprite as u32 * 64
}

fn sprite_word(sprite: usize, index: usize) -> u16 {
    0x4000 | ((sprite as u16) << 8) | index as u16
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SpriteWord {
    line: u16,
    slot: u16,
    register: u16,
    word: u16,
    pointer: u32,
}

struct SpriteProgress {
    output: [SpriteWord; SPRITE_WORDS],
    count: usize,
    bitplane_words: [(u16, u16, u16); 2],
    bitplanes: usize,
    denied: bool,
}

impl Default for SpriteProgress {
    fn default() -> Self {
        Self {
            output: [SpriteWord::default(); SPRITE_WORDS],
            count: 0,
            bitplane_words: [(0, 0, 0); 2],
            bitplanes: 0,
            denied: false,
        }
    }
}

pub(super) fn sprites(options: &Options) -> Result<Report, String> {
    let mut ram = make_ram();
    for sprite in 0..SPRITE_COUNT {
        let start = 0x1b40 + sprite as u16 * 2;
        let stop = 0x1d00;
        let data_words = if sprite == 0 { 3 } else { 4 };
        let base = sprite_base(sprite);
        ram.write_chip_word_debug(base, start);
        ram.write_chip_word_debug(base + 2, stop);
        for index in 0..data_words {
            ram.write_chip_word_debug(base + 4 + 2 * index as u32, sprite_word(sprite, index));
        }
    }
    for (index, word) in OVERLAP_PLANE_WORDS.into_iter().enumerate() {
        ram.write_chip_word_debug(DISPLAY_BASES[0] + 2 * index as u32, word);
    }
    let ccks = SPRITE_LINES * PAL_LINE_CCKS;
    let expected_work = json!({
        "units": ccks, "lines": SPRITE_LINES, "sprite_words": SPRITE_WORDS,
        "bitplane_words": 2, "denied_sprite_fetches": 1,
    });
    let expected = expected_sprite_output();

    measure(
        options,
        Workload {
            id: "AGN-03",
            fixture: "pal-eight-sprite-streams-with-bitplane-denial-v1",
            unit: "cck",
            expected: expected_work,
        },
        || {
            let mut agnus = Agnus::new(AgnusModel::OcsPal8371);
            agnus.vpos = 24;
            agnus.hpos = 226;
            agnus.sprpt = std::array::from_fn(sprite_base);
            agnus.bplpt[0] = DISPLAY_BASES[0];
            agnus.dma.write_dmacon(0x8320);
            agnus.dma.set_bplcon0(0x9000);
            agnus.dma.set_vstart(27);
            agnus.dma.set_vstop(28);
            agnus.dma.set_ddfstrt(16);
            agnus.dma.set_ddfstop(16);
            Ok((agnus, SpriteProgress::default()))
        },
        |(agnus, result)| {
            for _ in 0..ccks {
                step(agnus, &mut ram);
                if let Some((_, value)) = agnus.poll_bpl_dma() {
                    if let Some(word) = result.bitplane_words.get_mut(result.bitplanes) {
                        *word = (agnus.vpos, agnus.hpos, value);
                    }
                    result.bitplanes += 1;
                    if (agnus.vpos, agnus.hpos) == (27, 23)
                        && agnus.dma.current_owner == DmaChannel::Bitplane(0)
                        && agnus.sprpt[0] == SPRITE_BASE + 6
                        && agnus.pending_dma_write.is_none()
                    {
                        result.denied = true;
                    }
                }
                if let Some((register, word)) = agnus.pending_dma_write.take() {
                    let offset = register
                        .checked_sub(0x140)
                        .ok_or_else(|| format!("Unexpected sprite register {register:#06x}"))?;
                    let sprite = usize::from(offset / 8);
                    let pointer = agnus
                        .sprpt
                        .get(sprite)
                        .copied()
                        .ok_or_else(|| format!("Unexpected sprite register {register:#06x}"))?;
                    // Agnus receives position/control on the board's common
                    // register path. The fixture records data at the RGA latch.
                    let accepted = match offset % 8 {
                        0 => agnus.set_sprpos(sprite, word),
                        2 => agnus.set_sprctl(sprite, word),
                        4 | 6 => true,
                        _ => false,
                    };
                    require(accepted, || {
                        format!("Sprite register {register:#06x} rejected word {word:#06x}")
                    })?;
                    if let Some(output) = result.output.get_mut(result.count) {
                        *output = SpriteWord {
                            line: agnus.vpos,
                            slot: agnus.hpos,
                            register,
                            word,
                            pointer,
                        };
                    }
                    result.count += 1;
                }
            }
            Ok(())
        },
        |(agnus, result), ()| {
            require(result.count == SPRITE_WORDS, || {
                format!(
                    "Expected {SPRITE_WORDS} sprite words, observed {}",
                    result.count
                )
            })?;
            for (actual, expected) in result.output.iter().zip(&expected) {
                require(actual == expected, || {
                    format!("Expected sprite transfer {expected:?}, observed {actual:?}")
                })?;
            }
            require(
                result.bitplanes == 2
                    && result.denied
                    && result.bitplane_words
                        == [
                            (27, 19, OVERLAP_PLANE_WORDS[0]),
                            (27, 23, OVERLAP_PLANE_WORDS[1]),
                        ],
                || {
                    format!("Expected two bitplane reads with a denied sprite fetch at line 27 slot 23, observed {:?}, denial={}",
                    result.bitplane_words, result.denied)
                },
            )?;
            require(
                (agnus.vpos, agnus.hpos) == (30, 226)
                    && agnus.sprpt
                        == std::array::from_fn(|sprite| {
                            sprite_base(sprite) + if sprite == 0 { 14 } else { 16 }
                        })
                    && agnus.sprite_dma.state().sprite_dma_active == [false; SPRITE_COUNT],
                || {
                    format!(
                        "Sprite streams ended at ({}, {}) with pointers {:?} and activity {:?}",
                        agnus.vpos,
                        agnus.hpos,
                        agnus.sprpt,
                        agnus.sprite_dma.state().sprite_dma_active
                    )
                },
            )?;
            Ok(json!({
                "units": ccks, "lines": SPRITE_LINES, "sprite_words": result.count,
                "bitplane_words": result.bitplanes, "denied_sprite_fetches": usize::from(result.denied),
            }))
        },
    )
}

fn expected_sprite_output() -> Vec<SpriteWord> {
    // At line 27 the bitplane owns sprite 0's second opportunity, so its
    // stream has one fewer data word before reaching the same terminator row.
    let mut output = Vec::with_capacity(SPRITE_WORDS);
    for line in [25, 27, 28, 29] {
        for sprite in 0..SPRITE_COUNT {
            let denied_before = sprite == 0 && line >= 28;
            for phase in 0..2 {
                if sprite == 0 && line == 27 && phase == 1 {
                    continue;
                }
                let index = match line {
                    25 => phase,
                    27 => 2 + phase,
                    28 => 4 + phase - usize::from(denied_before),
                    _ => 6 + phase - usize::from(denied_before),
                };
                let word = match (line, phase) {
                    (25, 0) => 0x1b40 + sprite as u16 * 2,
                    (25, _) => 0x1d00,
                    (29, _) => 0,
                    _ => sprite_word(sprite, index - 2),
                };
                let register = 0x140
                    + sprite as u16 * 8
                    + phase as u16 * 2
                    + if matches!(line, 27 | 28) { 4 } else { 0 };
                output.push(SpriteWord {
                    line,
                    slot: 21 + 4 * sprite as u16 + 2 * phase as u16,
                    register,
                    word,
                    pointer: sprite_base(sprite) + 2 * (index as u32 + 1),
                });
            }
        }
    }
    output
}
