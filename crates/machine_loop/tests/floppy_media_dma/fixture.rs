#![allow(dead_code)]

use super::common::{self, MachineHarness};
use config::{custom_reg, A500Preset, VideoStandard};
use machine_loop::{
    floppy::{FloppyDisk, Track},
    A500Machine,
};

pub fn mounted(standard: VideoStandard, side: u8, disk: FloppyDisk) -> A500Machine {
    let mut harness = MachineHarness::new_with_preset(A500Preset::Standard1Mb);
    if standard == VideoStandard::Ntsc {
        harness.machine = A500Machine::new(config::A500Config::standard_1mb(standard));
        harness.machine.set_boot_overlay(false);
    }
    // CPU contends for Chip RAM while incrementing D0.
    harness.load_cpu_code(0x10000, &[0x7000, 0x5280, 0x60fc]);
    let m = &mut harness.machine;
    m.floppy.drive_mut(0).insert_disk(disk);
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, if side == 0 { 0x77 } else { 0x73 });
    m.step_cycles(2);
    // Prepare a steady drive aligned to INDEX before timing the RAM transfer.
    advance_drive_clock(m, standard.color_clock_hz().div_ceil(2));
    assert!(m.floppy.drive(0).is_ready());
    align_to_index(m, standard);
    harness.machine
}

// Move the drive while keeping the motherboard and its pending capture parked.
pub fn advance_drive_clock(m: &mut A500Machine, ticks: u32) {
    for tick in 1..=ticks {
        m.floppy.step_at(m.cck.wrapping_add(u64::from(tick)));
    }
    m.floppy.rebase_cck(m.cck);
}

pub fn align_to_index(m: &mut A500Machine, standard: VideoStandard) {
    let mut ticks = 0u32;
    loop {
        let released = m.floppy.pins.index_high;
        ticks += 1;
        m.floppy.step_at(m.cck.wrapping_add(u64::from(ticks)));
        if released && !m.floppy.pins.index_high {
            break;
        }
        assert!(ticks <= standard.color_clock_hz() / 5);
    }
    m.floppy.rebase_cck(m.cck);
}

/// Keep the penultimate DMA word near the same Agnus request slot when
/// changing the fixture from 100,000 to the synthesized cell count.
pub fn sector_dma_phase(standard: VideoStandard, uniform_phase: u16, trailing_bit: u32) -> u16 {
    let turn = u64::from(standard.color_clock_hz() / 5);
    let trailing_bit = u64::from(trailing_bit);
    let uniform_cck = (trailing_bit * turn).div_ceil(100_000);
    let sector_cck = (trailing_bit * turn).div_ceil(turn / 7);
    uniform_phase + (uniform_cck - sector_cck) as u16
}

pub fn start_dma(m: &mut A500Machine, address: u16, length: u16, sync: u16) {
    assert!(m
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTL, address));
    assert!(m.memory_bus.paula.set_dsksync(sync));
    assert!(m.memory_bus.paula.set_adkcon(0x8500));
    assert!(m
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8210));
    assert!(m.memory_bus.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(!m.memory_bus.paula.dma_active);
    assert!(m.memory_bus.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(m.memory_bus.paula.dma_active);
    assert_ne!(m.memory_bus.paula.peek_dskbytr() & 0x4000, 0);
}

pub fn complete(machine: &mut A500Machine) -> Vec<(u64, u16)> {
    let mut transfers = Vec::new();
    let mut pointer = machine.memory_bus.agnus.dskpt;
    for _ in 0..800_000 {
        machine.step_cck();
        if machine.memory_bus.agnus.dskpt != pointer {
            assert_eq!(machine.memory_bus.agnus.dskpt, pointer + 2);
            transfers.push((
                machine.cck,
                machine.memory_bus.memory.read_chip_word_debug(pointer),
            ));
            pointer += 2;
        }
        if !machine.memory_bus.paula.dma_active {
            return transfers;
        }
    }
    panic!("autonomous DMA timed out");
}

pub fn write_sector(m: &mut A500Machine, raw: &[u8]) {
    for (i, bytes) in raw.chunks_exact(2).enumerate() {
        m.memory_bus.memory.write_chip_word_debug(
            0x2000 + 2 * i as u32,
            u16::from_be_bytes([bytes[0], bytes[1]]),
        );
    }
    start_dma(m, 0x2000, 0xc000 | (raw.len() as u16 / 2), 0x4489);
}

pub fn collect_tracks(m: &mut A500Machine) -> Vec<(usize, usize, Track)> {
    let mut tracks = Vec::new();
    m.floppy.collect_changed_tracks(|change| {
        tracks.push((change.drive, change.surface, change.track.clone()));
    });
    tracks
}

pub fn finish_sector(m: &mut A500Machine) {
    complete(m);
    assert!(
        !m.floppy.pins.write_enable_high,
        "FIFO is still draining after DMA completion"
    );
    assert!(collect_tracks(m).is_empty());
    for _ in 0..1_000 {
        m.step_cck();
        if m.floppy.pins.write_enable_high {
            return;
        }
    }
    panic!("write gate did not close");
}
