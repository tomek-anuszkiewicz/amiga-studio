use super::common::{self, MachineHarness};
use config::{custom_reg, A500Preset, VideoStandard};
use machine_loop::{floppy, A500Machine};

pub(super) fn mounted(standard: VideoStandard, side: u8, adf: &[u8]) -> A500Machine {
    let mut harness = MachineHarness::new_with_preset(A500Preset::Standard1Mb);
    if standard == VideoStandard::Ntsc {
        harness.machine = A500Machine::new(config::A500Config::standard_1mb(standard));
        harness.machine.physical_memory.map_chip_ram_to_low_memory();
    }
    // CPU contends for Chip RAM while incrementing D0.
    harness.load_cpu_code(0x10000, &[0x7000, 0x5280, 0x60fc]);
    let m = &mut harness.machine;
    assert!(m.floppy.drive_mut(0).insert_disk(adf));
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, if side == 0 { 0x77 } else { 0x73 });
    m.step_cycles(2);
    // Prepare a steady drive aligned to sector zero before timing the RAM transfer.
    advance_drive_clock(m, standard.color_clock_hz().div_ceil(2));
    assert!(m.floppy.drive(0).is_ready());
    align_to_index(m, standard);
    harness.machine
}

// Move the drive while keeping the motherboard and its pending capture parked.
pub(super) fn advance_drive_clock(m: &mut A500Machine, ticks: u32) {
    for tick in 1..=ticks {
        m.floppy.step_at(m.cck.wrapping_add(u64::from(tick)));
    }
    m.floppy.rebase_cck(m.cck);
}

pub(super) fn align_to_index(m: &mut A500Machine, standard: VideoStandard) {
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

pub(super) fn start_dma(m: &mut A500Machine, address: u16, length: u16, sync: u16) {
    assert!(m
        .memory_bus()
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTL, address, "DMA"));
    assert!(m.paula.set_dsksync(sync));
    assert!(m.paula.set_adkcon(0x8500));
    assert!(m
        .memory_bus()
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8210, "DMA"));
    assert!(m.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(!m.paula.dma_active);
    assert!(m.paula.set_dsklen(length));
    m.step_cycles(3);
    assert!(m.paula.dma_active);
    assert_ne!(m.paula.peek_dskbytr() & 0x4000, 0);
}

pub(super) fn reading(standard: VideoStandard, side: u8, words: u16) -> A500Machine {
    let mut machine = mounted(standard, side, &vec![0; floppy::FORMATTED_DISK_BYTES]);
    // Keep an earlier word queued at the end of the header and wrap reads.
    machine.agnus.hpos = 120;
    start_dma(&mut machine, 0x2000, 0x8000 | words, 0x4489);
    machine
}

pub(super) fn complete(machine: &mut A500Machine) -> Vec<(u64, u16)> {
    let mut transfers = Vec::new();
    let mut pointer = machine.agnus.dskpt;
    for _ in 0..800_000 {
        machine.step_cck();
        if machine.agnus.dskpt != pointer {
            assert_eq!(machine.agnus.dskpt, pointer + 2);
            transfers.push((
                machine.cck,
                machine.physical_memory.read_chip_word_debug(pointer),
            ));
            pointer += 2;
        }
        if !machine.paula.dma_active {
            return transfers;
        }
    }
    panic!("autonomous DMA timed out");
}

// Give the sector a nonzero label and independently repair its header checksum.
pub(super) fn labeled_sector(number: u8, data: &[u8; 512]) -> Vec<u8> {
    let mut raw = floppy::encode_amiga_sector(0, number, data);
    raw[19] ^= 1;
    raw[55] ^= 1;
    let mut previous = raw[7];
    for byte in &mut raw[8..] {
        let data = *byte & 0x55;
        *byte = data | (!(data << 1 | data >> 1 | previous << 7) & 0xaa);
        previous = *byte;
    }
    raw
}

pub(super) fn write_sector(m: &mut A500Machine, raw: &[u8]) {
    for (i, bytes) in raw.chunks_exact(2).enumerate() {
        m.physical_memory.write_chip_word_debug(
            0x2000 + 2 * i as u32,
            u16::from_be_bytes([bytes[0], bytes[1]]),
        );
    }
    start_dma(m, 0x2000, 0xc000 | (raw.len() as u16 / 2), 0x4489);
}

pub(super) fn finish_sector(m: &mut A500Machine) {
    complete(m);
    assert!(
        !m.floppy.pins.write_enable_high,
        "FIFO is still draining after DMA completion"
    );
    assert!(m.floppy.take_floppy_recordings().is_empty());
    for _ in 0..1_000 {
        m.step_cck();
        if m.floppy.pins.write_enable_high {
            return;
        }
    }
    panic!("write gate did not close");
}
