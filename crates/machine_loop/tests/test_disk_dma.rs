//! Deterministic raw pulses and RAM words; no drive media or firmware execution.
#![allow(clippy::unwrap_used)]

use config::{custom_reg, A500Config, VideoStandard};
use machine_loop::{A500Machine, A500State};

fn active(standard: VideoStandard, hpos: u16, length: u16, control: u16) -> A500Machine {
    let mut machine = A500Machine::new(A500Config::bare_512k(standard));
    machine.cpu.state.set_stopped(true);
    machine.memory_bus.agnus.vpos = 100;
    machine.memory_bus.agnus.hpos = hpos;
    machine.memory_bus.agnus.dskpt = 0x2000;
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8210));
    assert!(machine.memory_bus.paula.set_adkcon(0x8000 | control));
    assert!(machine.memory_bus.paula.set_dsklen(length));
    machine.step_cycles(3);
    assert!(machine.memory_bus.paula.set_dsklen(length));
    machine.step_cck();
    machine
}

fn bits(machine: &mut A500Machine, value: u16, count: u8) {
    for bit in (0..count).rev() {
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            value & (1 << bit) == 0,
            machine.floppy.pins.index_high,
        );
        machine.step_cck();
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            true,
            machine.floppy.pins.index_high,
        );
        machine.step_cycles(6);
    }
}

#[test]
fn read_dma_resumes_partial_input_and_transfers_distinct_fifo_words_once() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        // Leave the second word waiting for RAM when the third assembles.
        let mut machine = active(standard, 150, 0x8003, 0x0500);
        bits(&mut machine, 0x4489, 16);
        bits(&mut machine, 0x5a42 >> 11, 5);
        assert_eq!(machine.memory_bus.agnus.dskpt, 0x2000);
        let json = serde_json::to_string(&machine.save_state()).unwrap();
        let state: A500State = serde_json::from_str(&json).unwrap();
        let mut restored = A500Machine::new(A500Config::default());
        restored.load_state(&state);
        for target in [&mut machine, &mut restored] {
            bits(target, 0x5a42, 11);
            bits(target, 0xa55a, 16);
            bits(target, 0xcc33, 16);
            target.step_cycles(500);
            assert_eq!(target.memory_bus.agnus.dskpt, 0x2006);
            for (address, expected) in [
                (0x2000, 0x5a42),
                (0x2002, 0xa55a),
                (0x2004, 0xcc33),
                (0x2006, 0),
            ] {
                assert_eq!(
                    target.memory_bus.memory.read_chip_word_debug(address),
                    expected
                );
            }
            assert_eq!(target.memory_bus.paula.dsklen & 0x3fff, 0);
            assert!(!target.memory_bus.paula.dma_active);
            assert_eq!(target.memory_bus.paula.disk.buffered_words(), 0);
            assert_eq!(target.memory_bus.paula.interrupts.intreq & 0x1002, 0x1002);
        }
        assert_eq!(machine.save_state(), restored.save_state());
    }
}

#[test]
fn write_dma_fetches_ram_into_paula_and_serializes_all_buffered_words() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = active(standard, 40, 0xc003, 0x0100);
        let words = [0x8001u16, 0x5a42, 0xffff];
        for (index, word) in words.into_iter().enumerate() {
            machine
                .memory_bus
                .memory
                .write_chip_word_debug(0x2000 + index as u32 * 2, word);
        }
        let mut serial = Vec::new();
        let mut bit_phase = None;
        let mut grants = Vec::new();
        let mut previous_pointer = machine.memory_bus.agnus.dskpt;
        for _ in 0..1000 {
            machine.step_cck();
            if machine.memory_bus.agnus.dskpt != previous_pointer {
                grants.push(machine.memory_bus.agnus.hpos);
                previous_pointer = machine.memory_bus.agnus.dskpt;
            }
            if machine.memory_bus.paula.pins.disk_write_enable {
                let phase = bit_phase.get_or_insert(0usize);
                if *phase % 7 == 0 {
                    serial.push(!machine.memory_bus.paula.pins.disk_write_high);
                }
                *phase += 1;
            }
        }
        let expected: Vec<bool> = words
            .into_iter()
            .flat_map(|word| (0..16).rev().map(move |bit| word & (1 << bit) != 0))
            .collect();
        assert_eq!(serial, expected);
        assert_eq!(grants, [7, 9, 11]);
        assert_eq!(machine.memory_bus.agnus.dskpt, 0x2006);
        assert_eq!(machine.memory_bus.paula.interrupts.intreq & 2, 2);
        assert!(!machine.memory_bus.paula.pins.disk_write_enable);
        assert!(machine.floppy.pins.write_enable_high);
        assert!(machine
            .floppy
            .drives()
            .iter()
            .all(|drive| !drive.disk_inserted));
    }
}

#[test]
fn stale_disk_grant_without_data_does_not_transfer_or_advance_counts() {
    use config::chip_ram::ChipRamAccess;
    let mut machine = A500Machine::new(A500Config::default());
    machine.cpu.state.set_stopped(true);
    machine.memory_bus.agnus.dskpt = 0x100;
    machine.memory_bus.agnus.pending_dsk_dma_slot = Some(0x100);
    machine
        .memory_bus
        .memory
        .write_chip_word_debug(0x100, 0xabcd);
    let before = (
        machine.memory_bus.paula.dsklen,
        machine.memory_bus.paula.disk.buffered_words(),
    );
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.dskpt, 0x100);
    assert_eq!(
        (
            machine.memory_bus.paula.dsklen,
            machine.memory_bus.paula.disk.buffered_words()
        ),
        before
    );
    assert_eq!(
        machine.memory_bus.memory.read_chip_word_debug(0x100),
        0xabcd
    );
    // No storage access was admitted by the stale grant in this same CCK.
    assert_eq!(
        machine
            .memory_bus
            .memory
            .chip_ram_for_dma()
            .read_chip_word(0x100),
        0xabcd
    );
}

#[cfg(not(feature = "final"))]
mod dma_admission {
    use super::*;
    use agnus::dma::DmaChannel;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    const DISK_ADDRESS: u32 = 0x2000;
    const DISK_WORD: u16 = 0x5a42;
    const RAM_SENTINEL: u16 = 0xabcd;

    fn pending_disk_store() -> A500Machine {
        let mut machine = active(VideoStandard::Pal, 150, 0x8002, 0x0500);
        // Keep Paula receiving words while Agnus cannot grant a disk transfer.
        machine.memory_bus.agnus.dma.write_dmacon(0x0010);
        bits(&mut machine, 0x4489, 16);
        bits(&mut machine, DISK_WORD, 16);
        assert_eq!(machine.memory_bus.paula.disk_dma_word(), Some(DISK_WORD));
        assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 1);
        assert_eq!(machine.memory_bus.agnus.dskpt, DISK_ADDRESS);
        machine.memory_bus.agnus.pending_dsk_dma_slot = Some(DISK_ADDRESS);
        machine
            .memory_bus
            .memory
            .write_chip_word_debug(DISK_ADDRESS, RAM_SENTINEL);
        machine
    }

    fn assert_disk_store_rejected(
        machine: &A500Machine,
        failure: std::thread::Result<bool>,
        expected_owner: DmaChannel,
        reason: &str,
    ) {
        assert_eq!(machine.memory_bus.agnus.dma.current_owner, expected_owner);
        assert_eq!(
            machine.memory_bus.memory.read_chip_word_debug(DISK_ADDRESS),
            RAM_SENTINEL,
            "disk store reached RAM in a {expected_owner:?} slot"
        );
        assert_eq!(machine.memory_bus.paula.disk_dma_word(), Some(DISK_WORD));
        assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 1);
        assert_eq!(machine.memory_bus.paula.dsklen & 0x3fff, 2);
        assert_eq!(machine.memory_bus.agnus.dskpt, DISK_ADDRESS);
        let message = failure
            .err()
            .and_then(|error| error.downcast::<String>().ok());
        assert!(
            message.as_ref().is_some_and(|message| {
                message.contains("Chip RAM DMA word write") && message.contains(reason)
            }),
            "expected a rejected DMA write in a {expected_owner:?} slot, got {message:?}"
        );
    }

    #[test]
    fn disk_store_requires_a_dma_word_grant() {
        for (next_hpos, cpu_request, owner) in [
            (50, true, DmaChannel::Cpu),
            (50, false, DmaChannel::None),
            (1, false, DmaChannel::Refresh),
        ] {
            let mut machine = pending_disk_store();
            machine.memory_bus.agnus.hpos = next_hpos - 1;
            machine.memory_bus.agnus.dma.cpu_request_pending = cpu_request;
            let failure = catch_unwind(AssertUnwindSafe(|| machine.step_cck()));
            assert_disk_store_rejected(&machine, failure, owner, "without a DMA grant");
        }
    }

    #[test]
    fn copper_fetch_and_disk_store_share_one_dma_transfer() {
        let mut machine = pending_disk_store();
        let copper_address = 0x1000;
        let copper_word = 0x0180;
        machine.memory_bus.agnus.hpos = 49;
        machine.memory_bus.agnus.dma.write_dmacon(0x8280);
        machine.memory_bus.agnus.copper.set_dma_enabled(true);
        machine.memory_bus.agnus.copper.cop1lc = copper_address;
        machine.memory_bus.agnus.copper.restart_list1();
        machine
            .memory_bus
            .memory
            .write_chip_word_debug(copper_address, copper_word);

        let failure = catch_unwind(AssertUnwindSafe(|| machine.step_cck()));

        assert_eq!(machine.memory_bus.agnus.copper.ir1, copper_word);
        assert_eq!(machine.memory_bus.agnus.copper.cop_pc, copper_address + 2);
        assert_disk_store_rejected(
            &machine,
            failure,
            DmaChannel::Copper,
            "second DMA transfer in the same CCK",
        );
    }
}
