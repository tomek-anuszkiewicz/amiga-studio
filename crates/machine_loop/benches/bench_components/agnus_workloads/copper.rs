use agnus::copper::CopperState;
use agnus::dma::DmaChannel;
use agnus::{Agnus, AgnusModel};
use serde_json::json;

use super::{make_ram, measure, require, step, Options, Report, Workload};

const LIST: u32 = 0x1000;
const START: u16 = 0x2f;
const END: u16 = 0x4a;
const WORDS: [u16; 8] = [
    0x643d, 0xfff8, // WAIT masks the lower horizontal bits to match at $38.
    0x6445, 0xfff9, // SKIP masks the same bits to match by $42.
    0x0180, 0x0123, // Suppressed MOVE, although both words must be fetched.
    0x0182, 0x0456,
];
const FETCH_SLOTS: [u16; 8] = [0x30, 0x32, 0x40, 0x42, 0x44, 0x46, 0x48, 0x4a];
const DENIED_SLOTS: [u16; 4] = [0x38, 0x3a, 0x3c, 0x3e];

#[derive(Default)]
struct ListResult {
    waits: u16,
    denies: usize,
    fetches: usize,
    reads: [(u16, u32, u16); WORDS.len()],
    moves: usize,
    output: Option<(u16, u16)>,
    skip_latch: [bool; 2],
    bitplane_words: u16,
}

pub(super) fn run(options: &Options) -> Result<Report, String> {
    let mut ram = make_ram();
    for (index, word) in WORDS.into_iter().enumerate() {
        ram.write_chip_word_debug(LIST + 2 * index as u32, word);
    }
    let expected_work = json!({
        "units": 1, "ccks": END - START, "wait_ccks": 6, "denied_fetches": DENIED_SLOTS.len(),
        "copper_fetches": WORDS.len(), "bitplane_fetches": 8, "moves": 1,
    });
    measure(
        options,
        Workload {
            id: "COP-02",
            fixture: "copper-masked-wait-skip-hires-contention-v1",
            unit: "list",
            expected: expected_work,
        },
        || {
            let mut agnus = Agnus::new(AgnusModel::OcsPal8371);
            agnus.vpos = 100;
            agnus.hpos = START;
            agnus.dma.write_dmacon(0x8380);
            agnus.dma.set_bplcon0(0xc000);
            agnus.dma.set_ddfstrt(0x38);
            agnus.dma.set_ddfstop(0x38);
            agnus.copper.cop1lc = LIST;
            agnus.copper.restart_list1();
            agnus.copper.set_dma_enabled(true);
            Ok(agnus)
        },
        |agnus| {
            let mut result = ListResult::default();
            for _ in START..END {
                let address = agnus.copper.cop_pc;
                let state = agnus.copper.state;
                step(agnus, &mut ram);
                result.waits += u16::from(agnus.copper.state == CopperState::Waiting);
                result.bitplane_words += u16::from(agnus.poll_bpl_dma().is_some());
                if agnus.dma.current_owner == DmaChannel::Copper {
                    let word = if state == CopperState::FetchIR2 {
                        agnus.copper.ir2
                    } else {
                        agnus.copper.ir1
                    };
                    if let Some(read) = result.reads.get_mut(result.fetches) {
                        *read = (agnus.hpos, address, word);
                    }
                    result.fetches += 1;
                }
                if DENIED_SLOTS.contains(&agnus.hpos)
                    && matches!(agnus.dma.current_owner, DmaChannel::Bitplane(_))
                    && agnus.copper.is_active_fetching()
                    && agnus.copper.cop_pc == address
                {
                    result.denies += 1;
                }
                if let Some(output) = agnus.poll_copper_write() {
                    result.output = Some(output);
                    result.moves += 1;
                }
                match agnus.hpos {
                    0x42 => result.skip_latch[0] = agnus.copper.discard_next,
                    0x46 => result.skip_latch[1] = agnus.copper.discard_next,
                    _ => {}
                }
            }
            Ok(result)
        },
        |agnus, result| {
            let expected_reads = std::array::from_fn(|index| {
                (FETCH_SLOTS[index], LIST + 2 * index as u32, WORDS[index])
            });
            require(
                result.fetches == WORDS.len()
                    && result.reads == expected_reads
                    && agnus.copper.cop_pc == LIST + 16,
                || {
                    format!("Expected Copper reads {expected_reads:?} and final pointer 0x1010, got {:?}, {} fetches and pointer {:#06x}",
                    result.reads, result.fetches, agnus.copper.cop_pc)
                },
            )?;
            require(
                result.waits == 6 && result.denies == 4 && result.bitplane_words == 8,
                || {
                    format!(
                        "Observed {} waiting CCKs, {} denied Copper fetches and {} bitplane words",
                        result.waits, result.denies, result.bitplane_words
                    )
                },
            )?;
            require(
                result.skip_latch == [true, false]
                    && result.moves == 1
                    && result.output == Some((0x0182, 0x0456)),
                || {
                    format!(
                        "Observed SKIP latch {:?}, {} MOVEs and final output {:?}",
                        result.skip_latch, result.moves, result.output
                    )
                },
            )?;
            Ok(json!({
                "units": 1, "ccks": agnus.hpos - START, "wait_ccks": result.waits,
                "denied_fetches": result.denies, "copper_fetches": result.fetches,
                "bitplane_fetches": result.bitplane_words, "moves": result.moves,
            }))
        },
    )
}
