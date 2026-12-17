use agnus::dma::DmaChannel;

use machine_loop::A500Machine;
use memory_bus::{A500Config, VideoStandard};
use paula::Paula;
use serde_json::json;

use super::{measure, require, Options, Report, Workload};

fn new_machine() -> A500Machine {
    A500Machine::new(A500Config::bare_512k(VideoStandard::Pal))
}

fn write_register(machine: &mut A500Machine, register: u16, value: u16) -> Result<(), String> {
    require(
        machine.memory_bus.write_custom_word(register, value),
        || format!("DMA fixture write to {register:#06x} was rejected"),
    )
}

const AUDIO_CHANNELS: usize = 4;
const AUDIO_WORDS: usize = 3 * AUDIO_CHANNELS;
const AUDIO_CCKS: u64 = 665;

fn audio_base(channel: usize) -> u32 {
    0x1000 + channel as u32 * 16
}

fn audio_word(channel: usize, transfer: usize) -> u16 {
    [0x5634, 0x1287, 0x7f80][transfer] + channel as u16 * 0x1010
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AudioWord {
    channel: usize,
    line: u16,
    slot: u16,
    next_pointer: u32,
    word: u16,
}

pub(super) fn audio(options: &Options) -> Result<Report, String> {
    measure(
        options,
        Workload {
            id: "AGN-05-audio",
            fixture: "machine-pal-four-audio-restarts-v1",
            unit: "audio_word",
            expected: json!({"units": AUDIO_WORDS, "ccks": AUDIO_CCKS, "restart_reads": AUDIO_CHANNELS}),
        },
        || {
            let mut machine = new_machine();
            machine.memory_bus.agnus.vpos = 100;
            machine.memory_bus.agnus.hpos = 32;
            for channel in 0..AUDIO_CHANNELS {
                let base = audio_base(channel);
                for (transfer, offset) in [8, 0, 2].into_iter().enumerate() {
                    machine
                        .memory_bus
                        .memory
                        .write_chip_word_debug(base + offset, audio_word(channel, transfer));
                }
                let register = 0x00a0 + channel as u16 * 16;
                for (offset, value) in [(0, 0), (2, base as u16), (4, 4), (6, 400), (8, 64)] {
                    write_register(&mut machine, register + offset, value)?;
                }
            }
            write_register(&mut machine, 0x0096, 0x820f)?;
            for _ in 0..4 {
                machine.step_subsystems_cck();
            }
            // Startup consumes the current pointer first. Paula then requests
            // another word with restart set, which must fetch from AUDxLC.
            machine.memory_bus.agnus.audpt = std::array::from_fn(|channel| audio_base(channel) + 8);
            Ok(machine)
        },
        |machine| {
            let start_cck = machine.cck;
            let mut delivered = [AudioWord::default(); AUDIO_WORDS];
            let mut count = 0;
            let mut pending = None::<AudioWord>;
            for _ in 0..AUDIO_CCKS {
                machine.step_subsystems_cck();
                if let Some(mut word) = pending.take() {
                    word.word = machine.memory_bus.paula.audio.channels[word.channel].dat;
                    if let Some(slot) = delivered.get_mut(count) {
                        *slot = word;
                    }
                    count += 1;
                }
                if let DmaChannel::Audio(channel) = machine.memory_bus.agnus.dma.current_owner {
                    let channel = usize::from(channel);
                    pending = Some(AudioWord {
                        channel,
                        line: machine.memory_bus.agnus.vpos,
                        slot: machine.memory_bus.agnus.hpos,
                        next_pointer: machine.memory_bus.agnus.audpt[channel],
                        word: 0,
                    });
                }
            }
            require(pending.is_none(), || {
                String::from("The final audio grant has no committed receiver word")
            })?;
            Ok((delivered, count, machine.cck - start_cck))
        },
        |machine, (delivered, count, ccks)| {
            require(*count == AUDIO_WORDS && *ccks == AUDIO_CCKS, || {
                format!("Expected {AUDIO_WORDS} audio words over {AUDIO_CCKS} CCKs, got {count} words over {ccks} CCKs")
            })?;
            let mut restart_reads = 0;
            for (index, actual) in delivered.iter().enumerate() {
                let transfer = index / AUDIO_CHANNELS;
                let channel = index % AUDIO_CHANNELS;
                let expected = AudioWord {
                    channel,
                    line: 101 + transfer as u16,
                    slot: 13 + channel as u16 * 2,
                    next_pointer: audio_base(channel) + [10, 2, 4][transfer],
                    word: audio_word(channel, transfer),
                };
                require(actual == &expected, || {
                    format!("Expected audio transfer {expected:?}, got {actual:?}")
                })?;
                if transfer == 1 {
                    restart_reads += 1;
                }
            }
            for (channel, audio) in machine.memory_bus.paula.audio.channels.iter().enumerate() {
                require(
                    audio.buffer == audio_word(channel, 1) && audio.dat == audio_word(channel, 2),
                    || {
                        format!(
                            "AUD{channel} has buffer {:#06x} and word {:#06x}",
                            audio.buffer, audio.dat
                        )
                    },
                )?;
            }
            Ok(json!({"units": count, "ccks": ccks, "restart_reads": restart_reads}))
        },
    )
}

const DISK_BASE: u32 = 0x2000;
const DISK_WORDS: [u16; 3] = [0x5a42, 0xa55a, 0xcc33];
const DISK_GUARD: u16 = 0xb8a7;
const DISK_BEAM_LINE: u16 = 100;
const DISK_CCKS: u64 = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DiskWord {
    slot: u16,
    next_pointer: u32,
    word: u16,
    remaining: u16,
}

fn preload_read_fifo(paula: &mut Paula) {
    for word in std::iter::once(0x4489).chain(DISK_WORDS) {
        for bit in (0..16).rev() {
            paula.pins.disk_read_high = word & (1 << bit) == 0;
            paula.step_cck();
            paula.pins.disk_read_high = true;
            for _ in 1..7 {
                paula.step_cck();
            }
        }
    }
}

pub(super) fn disk(options: &Options, to_disk: bool) -> Result<Report, String> {
    let (id, fixture) = if to_disk {
        ("AGN-05-disk-write", "machine-pal-ram-to-disk-fifo-v1")
    } else {
        (
            "AGN-05-disk-read",
            "machine-pal-disk-fifo-to-ram-and-empty-slot-v1",
        )
    };
    let no_supplier_expected = usize::from(!to_disk);
    measure(
        options,
        Workload {
            id,
            fixture,
            unit: "disk_word",
            expected: json!({"units": DISK_WORDS.len(), "ccks": DISK_CCKS, "empty_slots": no_supplier_expected}),
        },
        || {
            let mut machine = new_machine();
            machine.memory_bus.agnus.vpos = DISK_BEAM_LINE;
            machine.memory_bus.agnus.hpos = 40;
            machine.memory_bus.agnus.dskpt = DISK_BASE;
            for (index, word) in DISK_WORDS.into_iter().enumerate() {
                machine.memory_bus.memory.write_chip_word_debug(
                    DISK_BASE + index as u32 * 2,
                    if to_disk { word } else { DISK_GUARD },
                );
            }
            for address in [DISK_BASE - 2, DISK_BASE + 6] {
                machine
                    .memory_bus
                    .memory
                    .write_chip_word_debug(address, DISK_GUARD);
            }
            let length = if to_disk { 0xc003 } else { 0x8004 };
            write_register(&mut machine, 0x0096, 0x8210)?;
            write_register(&mut machine, 0x009e, if to_disk { 0x8100 } else { 0x8500 })?;
            write_register(&mut machine, 0x0024, length)?;
            for _ in 0..3 {
                machine.step_subsystems_cck();
            }
            write_register(&mut machine, 0x0024, length)?;
            machine.step_subsystems_cck();
            if !to_disk {
                preload_read_fifo(&mut machine.memory_bus.paula);
                require(
                    machine.memory_bus.paula.disk.buffered_words() == DISK_WORDS.len(),
                    || {
                        format!(
                            "Disk DMA fixture expected a full read FIFO, found {} words",
                            machine.memory_bus.paula.disk.buffered_words()
                        )
                    },
                )?;
            }
            machine.memory_bus.agnus.hpos = 0;
            Ok(machine)
        },
        |machine| {
            let start_cck = machine.cck;
            let mut delivered = [DiskWord::default(); DISK_WORDS.len()];
            let mut count = 0;
            let mut pending_slot = None;
            let mut empty = false;
            for _ in 0..DISK_CCKS - u64::from(!to_disk) {
                machine.step_subsystems_cck();
                let grant = (machine.memory_bus.agnus.dma.current_owner == DmaChannel::Disk)
                    .then_some(machine.memory_bus.agnus.hpos);
                let committed = if to_disk {
                    std::mem::replace(&mut pending_slot, grant)
                } else {
                    grant
                };
                if let Some(slot) = committed {
                    if let Some(output) = delivered.get_mut(count) {
                        *output = DiskWord {
                            slot,
                            next_pointer: machine.memory_bus.agnus.dskpt,
                            word: machine.memory_bus.paula.dskdat,
                            remaining: machine.memory_bus.paula.dsklen & 0x3fff,
                        };
                    }
                    count += 1;
                }
            }
            if !to_disk {
                // Script a stale request at the final disk slot of the next
                // line. The production board must see an empty Paula FIFO.
                machine.memory_bus.agnus.vpos = DISK_BEAM_LINE + 1;
                machine.memory_bus.agnus.hpos = 10;
                machine.memory_bus.agnus.disk_dma_requests[2] = true;
                machine.memory_bus.agnus.disk_dma_write[2] = false;
                let pointer = machine.memory_bus.agnus.dskpt;
                let remaining = machine.memory_bus.paula.dsklen;
                let supplier_empty = machine.memory_bus.paula.disk_dma_word().is_none();
                machine.step_subsystems_cck();
                empty = supplier_empty
                    && machine.memory_bus.agnus.dma.current_owner == DmaChannel::Disk
                    && pointer == machine.memory_bus.agnus.dskpt
                    && remaining == machine.memory_bus.paula.dsklen
                    && machine.memory_bus.agnus.pending_dsk_dma_slot.is_none();
            }
            require(pending_slot.is_none(), || {
                String::from("The final disk grant has no committed receiver word")
            })?;
            Ok((delivered, count, empty, machine.cck - start_cck))
        },
        |machine, (delivered, count, empty, ccks)| {
            require(
                *count == DISK_WORDS.len() && *ccks == DISK_CCKS && *empty != to_disk,
                || {
                    format!("Expected {} disk words over {DISK_CCKS} CCKs and {no_supplier_expected} empty slots, got {count} words over {ccks} CCKs and empty slot {empty}", DISK_WORDS.len())
                },
            )?;
            let last_count = u16::from(!to_disk);
            for (index, actual) in delivered.iter().enumerate() {
                let address = DISK_BASE + 2 * index as u32;
                let expected = DiskWord {
                    slot: 7 + 2 * index as u16,
                    next_pointer: address + 2,
                    word: DISK_WORDS[index],
                    remaining: 2 + last_count - index as u16,
                };
                require(actual == &expected, || {
                    format!("Expected disk transfer {expected:?}, got {actual:?}")
                })?;
                let ram_word = machine.memory_bus.memory.read_chip_word_debug(address);
                require(ram_word == expected.word, || {
                    format!(
                        "Disk RAM word {address:#06x} is {ram_word:#06x} instead of {:#06x}",
                        expected.word
                    )
                })?;
            }
            for address in [DISK_BASE - 2, DISK_BASE + 6] {
                require(
                    machine.memory_bus.memory.read_chip_word_debug(address) == DISK_GUARD,
                    || format!("Disk guard word at {address:#06x} changed"),
                )?;
            }
            require(
                machine.memory_bus.agnus.dskpt == DISK_BASE + 6
                    && machine.memory_bus.paula.dsklen & 0x3fff == last_count,
                || {
                    format!(
                        "Disk pointer {:#06x} with {} words remaining",
                        machine.memory_bus.agnus.dskpt,
                        machine.memory_bus.paula.dsklen & 0x3fff
                    )
                },
            )?;
            if !to_disk {
                // The copy preserves the final CCK's admission state. A
                // transfer on the empty grant would leave no access here.
                let mut ram = machine.memory_bus.memory.clone();
                let mut dma = ram.chip_ram_for_dma();
                dma.report_dma_grant(true);
                require(dma.read_chip_word(DISK_BASE + 6) == DISK_GUARD, || {
                    String::from("The empty slot changed the next word")
                })?;
            }
            Ok(json!({"units": count, "ccks": ccks, "empty_slots": usize::from(*empty)}))
        },
    )
}
