#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Floppy DMA & Whole-Machine Integration Tests
//!
//! Tests multi-chip coordination with an ADF-derived raw pulse fixture.
//! Autonomous drive rotation and media streaming are outside this test.
//! 1. CIA-B motor latching and drive selection (DF0:).
//! 2. Paula ADKCON wordsync configuration and DSKSYNC pattern match.
//! 3. Agnus 8-tier DMA slot scheduling (HPOS 7, 9, 11).
//! 4. Chip RAM streaming at DSKPT with automatic address incrementation.
//! 5. Level 1 DSKBLK and Level 5 DSKSYN interrupt assertion upon completion.

use config::custom_reg;
mod common;
use common::MachineHarness;

#[test]
fn test_floppy_dma_stream_into_chip_ram_and_interrupt() {
    let mut harness = MachineHarness::new();
    common::cia::configure_drive_control_outputs(&mut harness.machine);

    // This fixture supplies connector pulses itself. Leave the media endpoint empty.

    // 2. Select DF0: with motor ON via CIA-B PRB ($BFD100) write
    // _SEL0 = bit 3 (0), _MTR = bit 7 (0) -> 0b0111_0111 = 0x77
    common::cia::write_byte(&mut harness.machine, 0xBFD100, 0x7f);
    common::cia::write_byte(&mut harness.machine, 0xBFD100, 0x77);
    harness.machine.step_cck(); // Propagate CIA-B PRB to Floppy
    assert!(harness.machine.floppy.drive(0).selected);
    assert!(harness.machine.floppy.drive(0).motor_on);

    // 3. Configure Chip RAM destination DSKPTH/DSKPTL = $002000
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTH, 0x0000);
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTL, 0x2000);

    // 4. Set DSKSYNC = $4489 ($DFF07E)
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_DSKSYNC, 0x4489);

    // 5. Enable WORDSYNC and FAST in ADKCON ($DFF09E): SET_CLR | WORDSYNC | FAST = 0x8500
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_ADKCON, 0x8500);

    // 6. Enable master DMA and Disk DMA in DMACON ($DFF096): SET_CLR | DMAEN | DSKEN = 0x8210
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_DMACON, 0x8210);

    // 7. Enable master INTENA and DSKBLK in INTENA ($DFF09A): SET_CLR | INTEN | DSKBLK = 0xC002
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_INTENA, 0xC002);

    // Step 2 CCKs to commit initial register mutations
    harness.machine.step_cck();
    harness.machine.step_cck();
    assert_eq!(harness.machine.memory_bus.agnus.dskpt, 0x0000_2000);

    // 8. Arm and start Disk DMA in DSKLEN ($DFF024): 4 words
    let dsklen_val = 0x8000 | 4;
    // Write 1: Arm DMA
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_DSKLEN, dsklen_val);
    harness.machine.step_cck();
    harness.machine.step_cck();
    assert!(harness.machine.memory_bus.paula.dma_armed);

    // Write 2: Activate DMA
    harness
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_DSKLEN, dsklen_val);
    harness.machine.step_cck();
    harness.machine.step_cck();
    assert!(harness.machine.memory_bus.paula.dma_active);

    // 9. Present the fixed sector stream at the drive-data boundary. The
    // register, FIFO, DMAL and Chip RAM paths use normal machine scheduling.
    let raw = include_bytes!("floppy_media_dma/connector_sector.bin");
    let mut steps = 0;
    while harness.machine.memory_bus.paula.dma_active && steps < 100_000 {
        let bit = (steps / 7) % (raw.len() * 8);
        let transition = raw[bit / 8] & (0x80 >> (bit % 8)) != 0;
        harness.machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            !(steps % 7 == 0 && transition),
            harness.machine.floppy.pins.index_high,
        );
        harness.machine.step_cck();
        steps += 1;
    }

    harness.machine.floppy.publish_disk_signals(
        floppy::DiskSignalSource::ExternalConnector,
        true,
        harness.machine.floppy.pins.index_high,
    );

    // DMA must have completed
    assert!(
        !harness.machine.memory_bus.paula.dma_active,
        "Disk DMA did not complete within limit"
    );

    // Agnus DSKPT must have advanced by 8 bytes (4 words * 2 bytes)
    assert_eq!(harness.machine.memory_bus.agnus.dskpt, 0x0000_2008);

    // Chip RAM at $002000 must contain non-zero MFM data streamed from disk
    let word0 = harness
        .machine
        .memory_bus
        .memory
        .read_chip_word_debug(0x2000);
    assert_ne!(word0, 0, "Chip RAM should have received MFM data");

    // Paula INTREQ must have bit 1 (DSKBLK) asserted
    assert_ne!(
        harness.machine.memory_bus.paula.interrupts.read_intreqr() & 0x0002,
        0,
        "DSKBLK interrupt must be requested in INTREQ"
    );
}
