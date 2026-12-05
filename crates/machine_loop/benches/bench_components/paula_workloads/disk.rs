use paula::Paula;
use serde_json::json;

use super::super::measurement::{measure, Options, Report, Workload};

const CELL_CCKS: usize = 7;
const WORD_CCKS: usize = u16::BITS as usize * CELL_CCKS;
const DISK_SYNC_IRQ: u16 = 0x1000;
const DISK_BLOCK_IRQ: u16 = 0x0002;
const DISK_IRQS: u16 = DISK_SYNC_IRQ | DISK_BLOCK_IRQ;
const STRHOR: u16 = 0x03c;

fn arm(length: u16, control: u16) -> Result<Paula, String> {
    let mut paula = Paula::default();
    if !paula.set_dmacon(0x8210) || !paula.set_adkcon(0x8000 | control) || !paula.set_dsklen(length)
    {
        return Err("Paula did not accept disk arm setup writes".into());
    }
    paula.step_cck();
    paula.step_cck();
    if paula.dma_active || !paula.dma_armed || !paula.set_dsklen(length) {
        return Err("Paula did not arm disk DMA on the first DSKLEN write".into());
    }
    paula.step_cck();
    if !paula.dma_active || !paula.dma_armed {
        return Err("Paula did not start disk DMA on the second DSKLEN write".into());
    }
    Ok(paula)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DiskState {
    requests: u8,
    outstanding: u16,
    buffered: usize,
    active: bool,
    interrupts: u16,
}

fn capture(paula: &mut Paula) -> DiskState {
    paula.strobe_sync(STRHOR);
    DiskState {
        requests: paula.sync.dmal_frame as u8,
        outstanding: paula.dsklen & 0x3fff,
        buffered: paula.disk.buffered_words(),
        active: paula.dma_active,
        interrupts: paula.intreqr() & DISK_IRQS,
    }
}

const READ_WORDS: [u16; 6] = [0x4489, 0x9357, 0x2468, 0x5aa5, 0x3cc3, 0x8bb8];
const READ_CCKS: usize = READ_WORDS.len() * WORD_CCKS + 2;

#[derive(Debug)]
struct ReadObservation {
    boundaries: [DiskState; READ_WORDS.len() + 2],
    transfers: [Option<u16>; 5],
    first_sync: Option<usize>,
    first_completion: Option<usize>,
}

fn clock_read(paula: &mut Paula, high: bool, cck: usize, observe: &mut ReadObservation) {
    paula.pins.disk_read_high = high;
    paula.step_cck();
    let interrupts = paula.intreqr();
    if interrupts & DISK_SYNC_IRQ != 0 && observe.first_sync.is_none() {
        observe.first_sync = Some(cck);
    }
    if interrupts & DISK_BLOCK_IRQ != 0 && observe.first_completion.is_none() {
        observe.first_completion = Some(cck);
    }
}

fn clock_read_block(paula: &mut Paula, queued: bool, levels: &[bool]) -> ReadObservation {
    let mut observe = ReadObservation {
        boundaries: [DiskState::default(); READ_WORDS.len() + 2],
        transfers: [None; 5],
        first_sync: None,
        first_completion: None,
    };
    for (index, word) in levels.chunks_exact(WORD_CCKS).enumerate() {
        for (offset, &high) in word.iter().enumerate() {
            clock_read(paula, high, index * WORD_CCKS + offset + 1, &mut observe);
        }
        observe.boundaries[index] = capture(paula);
        if index == 1 || index == 2 || (index == 3 && !queued) {
            observe.transfers[index - 1] = paula.take_disk_dma_word();
        }
    }

    // The pending-FIFO variant services the last two grants only after the
    // final word and a further input word have passed the separator.
    for index in 0..2 {
        observe.transfers[3 + index] = paula.take_disk_dma_word();
        clock_read(paula, true, READ_CCKS - 1 + index, &mut observe);
        observe.boundaries[READ_WORDS.len() + index] = capture(paula);
    }
    observe
}

fn verify_read(paula: &Paula, observe: &ReadObservation, queued: bool) -> Result<(), String> {
    let requests = if queued {
        [0, 0x80, 0x80, 0x80, 0xa0, 0xa0, 0x80, 0]
    } else {
        [0, 0x80, 0x80, 0x80, 0, 0, 0, 0]
    };
    let depths = if queued {
        [0, 1, 1, 1, 2, 2, 1, 0]
    } else {
        [0, 1, 1, 1, 0, 0, 0, 0]
    };
    let outstanding = if queued {
        [4, 4, 3, 2, 2, 2, 1, 0]
    } else {
        [4, 4, 3, 2, 0, 0, 0, 0]
    };
    let transfers = if queued {
        [Some(0x9357), Some(0x2468), None, Some(0x5aa5), Some(0x3cc3)]
    } else {
        [Some(0x9357), Some(0x2468), Some(0x5aa5), None, None]
    };
    for (index, actual) in observe.boundaries.iter().enumerate() {
        let active = outstanding[index] != 0;
        let expected = DiskState {
            requests: requests[index],
            outstanding: outstanding[index],
            buffered: depths[index],
            active,
            interrupts: if active { DISK_SYNC_IRQ } else { DISK_IRQS },
        };
        if *actual != expected {
            return Err(format!(
                "disk read boundary {index} returned {actual:?}, expected {expected:?}"
            ));
        }
    }
    // Both sync and the deliberately dropped final word end on a one.
    // The separator samples three CCKs after that falling transition.
    let complete = if queued { READ_CCKS } else { 5 * WORD_CCKS - 3 };
    if observe.transfers != transfers
        || observe.first_sync != Some(WORD_CCKS - 3)
        || observe.first_completion != Some(complete)
        || paula.disk_dma_word().is_some()
        || paula.peek_dskbytr() & 0x00ff != 0xb8
    {
        return Err(format!(
            "disk read did not complete as scheduled: {observe:?}"
        ));
    }
    Ok(())
}

pub(super) fn read(options: &Options, queued: bool) -> Result<Report, String> {
    let (id, fixture) = if queued {
        ("PAU-03-read-queued", "paula-disk-read-queued-fifo-fast-v1")
    } else {
        ("PAU-03-read-empty", "paula-disk-read-empty-fifo-fast-v1")
    };
    let mut levels = Vec::with_capacity(READ_CCKS - 2);
    for word in READ_WORDS {
        for bit in (0..u16::BITS).rev() {
            levels.push(word & (1 << bit) == 0);
            levels.extend([true; CELL_CCKS - 1]);
        }
    }
    let expected = json!({
        "units": READ_CCKS,
        "input_bit_cells": READ_WORDS.len() * u16::BITS as usize,
        "dma_words": if queued { 4 } else { 3 },
        "sync_interrupts": 1,
        "block_interrupts": 1,
    });
    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "cck",
            expected: expected.clone(),
        },
        || arm(0x8004, 0x0500),
        |paula| Ok(clock_read_block(paula, queued, &levels)),
        |paula, observe| {
            verify_read(paula, observe, queued)?;
            Ok(expected.clone())
        },
    )
}

const WRITE_WORDS: [u16; 3] = [0xa55a, 0x8001, 0xffff];
const WRITE_BITS: usize = WRITE_WORDS.len() * u16::BITS as usize;
const WRITE_CCKS: usize = 1 + WRITE_BITS * CELL_CCKS + 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct WritePins {
    enabled: bool,
    high: bool,
}

pub(super) fn write(options: &Options) -> Result<Report, String> {
    let expected = json!({
        "units": WRITE_CCKS,
        "dma_words": WRITE_WORDS.len(),
        "output_bit_cells": WRITE_BITS,
        "output_pulses": WRITE_WORDS.iter().map(|word| word.count_ones()).sum::<u32>(),
        "block_interrupts": 1,
    });
    measure(
        options,
        Workload {
            id: "PAU-03-write",
            fixture: "paula-disk-write-full-fifo-fast-v1",
            unit: "cck",
            expected: expected.clone(),
        },
        || Ok((arm(0xc003, 0x0100)?, Vec::with_capacity(WRITE_CCKS))),
        |(paula, pins)| {
            let before = capture(paula);
            for word in WRITE_WORDS {
                if !paula.set_dskdat(word) {
                    return Err("Paula did not accept a DSKDAT write".into());
                }
            }
            paula.step_cck();
            pins.push(WritePins {
                enabled: paula.pins.disk_write_enable,
                high: paula.pins.disk_write_high,
            });
            let accepted = capture(paula);
            for _ in 1..WRITE_CCKS {
                paula.step_cck();
                pins.push(WritePins {
                    enabled: paula.pins.disk_write_enable,
                    high: paula.pins.disk_write_high,
                });
            }
            Ok((before, accepted))
        },
        |(paula, pins), &(before, accepted)| {
            let expected_before = DiskState {
                requests: 0xfc,
                outstanding: 3,
                buffered: 0,
                active: true,
                interrupts: 0,
            };
            let expected_accepted = DiskState {
                buffered: 3,
                interrupts: DISK_BLOCK_IRQ,
                ..DiskState::default()
            };
            if before != expected_before
                || accepted != expected_accepted
                || paula.disk.buffered_words() != 0
            {
                return Err(format!(
                    "disk write request, completion or FIFO differed: {before:?}, {accepted:?}"
                ));
            }
            if pins.len() != WRITE_CCKS {
                return Err(format!(
                    "disk write observed {} clocks, expected {WRITE_CCKS}",
                    pins.len()
                ));
            }
            for (cck, actual) in pins.iter().enumerate() {
                let expected = if (1..WRITE_CCKS - 1).contains(&cck) {
                    let cell = (cck - 1) / CELL_CCKS;
                    let bit = 15 - cell % 16;
                    let pulse =
                        (cck - 1) % CELL_CCKS == 0 && WRITE_WORDS[cell / 16] & (1 << bit) != 0;
                    WritePins {
                        enabled: true,
                        high: !pulse,
                    }
                } else {
                    WritePins {
                        enabled: false,
                        high: true,
                    }
                };
                if *actual != expected {
                    return Err(format!(
                        "disk write pins at CCK {} returned {actual:?}, expected {expected:?}",
                        cck + 1
                    ));
                }
            }
            Ok(expected.clone())
        },
    )
}
