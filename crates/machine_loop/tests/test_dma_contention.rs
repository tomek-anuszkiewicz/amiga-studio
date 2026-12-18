#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::A500Config;
use machine_loop::A500Machine;
use machine_loop::BusResult;

#[test]
fn test_fixed_dma_slot_cpu_wait_states() {
    let mut machine = A500Machine::new(A500Config::default());
    machine.reset();
    machine.set_boot_overlay(false);

    // 1. Refresh Slots (HPOS 1, 3, 5) unconditionally block Chip RAM & Slow RAM
    for target_hpos in [1, 3, 5] {
        machine.memory_bus.agnus.hpos = target_hpos - 1;
        machine.step_subsystems_cck();
        assert_eq!(machine.memory_bus.agnus.hpos, target_hpos);

        assert!(
            machine.memory_bus.is_chip_ram_blocked(),
            "HPOS {} must be blocked by DRAM Refresh",
            target_hpos
        );
        assert_eq!(
            machine.memory_bus.storage_cpu_bus().read_word(0x001000),
            BusResult::WaitState
        );
        assert_eq!(
            machine
                .memory_bus
                .storage_cpu_bus()
                .write_word(0x001000, 0x1234),
            BusResult::WaitState
        );
        assert_eq!(
            machine.memory_bus.storage_cpu_bus().read_word(0xC00000),
            BusResult::WaitState
        );
    }

    // 2. Idle slot (HPOS 50, outside fixed DMA and no bitplanes active)
    machine.memory_bus.agnus.hpos = 49;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, 50);
    assert!(!machine.memory_bus.is_chip_ram_blocked());
    assert!(matches!(
        machine.memory_bus.storage_cpu_bus().read_word(0x001000),
        BusResult::Ready(_)
    ));
    // Complete the read and give the independent write its setup CCK.
    // The write-data callback then occurs in a genuinely later machine CCK.
    for _ in 0..3 {
        machine.step_subsystems_cck();
    }
    assert_eq!(machine.memory_bus.agnus.hpos, 53);
    assert!(!machine.memory_bus.is_chip_ram_blocked());
    assert_eq!(
        machine
            .memory_bus
            .storage_cpu_bus()
            .write_word(0x001000, 0x5678),
        BusResult::Ready(())
    );
}

#[test]
fn test_fast_ram_immunity_under_heavy_dma() {
    // Configure ExpandedPowerUser with 4 MB Fast RAM at $200000..$5FFFFF
    let mut machine = A500Machine::new(A500Config::expanded_power_user(config::VideoStandard::Pal));
    machine.reset();
    machine.set_boot_overlay(false);

    // Write a test value to Fast RAM
    assert_eq!(
        machine
            .memory_bus
            .storage_cpu_bus()
            .write_word(0x200000, 0xABCD),
        BusResult::Ready(())
    );

    // Assert heavy DMA contention: Blitter Nasty + Refresh at HPOS 0
    machine
        .memory_bus
        .agnus
        .dma
        .write_dmacon(0x8000 | 0x0200 | 0x0400 | 0x0040); // DMAEN | BLTPRI | BLTEN
    machine.memory_bus.agnus.blitter.is_busy = true;
    machine.memory_bus.agnus.hpos = 0; // Steps to HPOS 1 (Refresh)
    machine.step_subsystems_cck();

    assert!(machine.memory_bus.is_chip_ram_blocked());

    // Chip RAM and Slow RAM stall with WaitState
    assert_eq!(
        machine.memory_bus.storage_cpu_bus().read_word(0x001000),
        BusResult::WaitState
    );
    assert_eq!(
        machine.memory_bus.storage_cpu_bus().read_word(0xC00000),
        BusResult::WaitState
    );

    // Fast RAM is 100% IMMUNE: reads and writes succeed immediately without wait states!
    assert_eq!(
        machine.memory_bus.storage_cpu_bus().read_word(0x200000),
        BusResult::Ready(0xABCD)
    );
    assert_eq!(
        machine
            .memory_bus
            .storage_cpu_bus()
            .write_word(0x200000, 0x9876),
        BusResult::Ready(())
    );
    assert_eq!(
        machine.memory_bus.storage_cpu_bus().read_word(0x200000),
        BusResult::Ready(0x9876)
    );
}

#[test]
fn test_bitplane_contention_scaling() {
    let mut machine = A500Machine::new(A500Config::default());
    machine.reset();

    // Enable DMA + Bitplanes: $8000 | 0x0200 | 0x0100 = $8300
    machine.memory_bus.agnus.dma.write_dmacon(0x8300);
    machine.memory_bus.agnus.dma.set_ddfstrt(0x0038);
    machine.memory_bus.agnus.dma.set_ddfstop(0x00D0);
    machine.memory_bus.agnus.vpos = 100; // Active display scanline

    let base = 0x0038;

    // Case 1: LoRes 4 Planes (BPLCON0 = 0x4000)
    machine.memory_bus.agnus.set_bplcon0(0x4000);
    for _ in 0..4 {
        machine.cck = machine.cck.wrapping_add(1);
        let (agnus, _, mut chip_ram) = machine.memory_bus.dma_parts();
        agnus.step_cck(&mut chip_ram);
    }

    // Slot 1: Plane 4 fetches -> Chip RAM blocked
    machine.memory_bus.agnus.hpos = base + 1 - 1;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, base + 1);
    assert!(machine.memory_bus.is_chip_ram_blocked());

    // Slot 0: Free for CPU -> zero wait states
    machine.memory_bus.agnus.hpos = base - 1;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, base);
    assert!(!machine.memory_bus.is_chip_ram_blocked());

    // Case 2: LoRes 6 Planes (BPLCON0 = 0x6000) -> cycle stealing on slots 6 and 2
    machine.memory_bus.agnus.set_bplcon0(0x6000);
    for _ in 0..4 {
        machine.cck = machine.cck.wrapping_add(1);
        let (agnus, _, mut chip_ram) = machine.memory_bus.dma_parts();
        agnus.step_cck(&mut chip_ram);
    }

    // Slot 6: Plane 5 steals cycle -> Chip RAM blocked!
    machine.memory_bus.agnus.hpos = base + 6 - 1;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, base + 6);
    assert!(machine.memory_bus.is_chip_ram_blocked());

    // Slot 2: Plane 6 steals cycle -> Chip RAM blocked!
    machine.memory_bus.agnus.hpos = base + 2 - 1;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, base + 2);
    assert!(machine.memory_bus.is_chip_ram_blocked());

    // Slot 0: Free for CPU -> zero wait states
    machine.memory_bus.agnus.hpos = base - 1;
    machine.step_subsystems_cck();
    assert_eq!(machine.memory_bus.agnus.hpos, base);
    assert!(!machine.memory_bus.is_chip_ram_blocked());

    // Case 3: HiRes 4 Planes (BPLCON0 = 0xC000) -> 100% CPU lock-out in DDF window
    machine.memory_bus.agnus.set_bplcon0(0xC000);
    for _ in 0..4 {
        machine.cck = machine.cck.wrapping_add(1);
        let (agnus, _, mut chip_ram) = machine.memory_bus.dma_parts();
        agnus.step_cck(&mut chip_ram);
    }
    for phase in 0..8 {
        machine.memory_bus.agnus.hpos = base + phase - 1;
        machine.step_subsystems_cck();
        assert_eq!(machine.memory_bus.agnus.hpos, base + phase);
        assert!(
            machine.memory_bus.is_chip_ram_blocked(),
            "HiRes 4 planes: phase {} must lock out the CPU",
            phase
        );
    }
}

#[test]
fn test_blitter_nasty_cpu_lockout_integration() {
    let mut machine = A500Machine::new(A500Config::default());
    machine.reset();
    machine.set_boot_overlay(false);

    // Enable DMA + Blitter Nasty: DMAEN (bit 9) | BLTPRI (bit 10) | BLTEN (bit 6)
    machine
        .memory_bus
        .agnus
        .dma
        .write_dmacon(0x8000 | 0x0200 | 0x0400 | 0x0040);
    // HRM 6, Table 6-2: D-only alternates writes with internal work.
    // BLTPRI gives priority to memory requests; it does not create transfers.
    machine.memory_bus.agnus.blitter.bltcon0 = 0x01FF;
    machine.memory_bus.agnus.blitter.bltdpt = 0x2000;
    machine.memory_bus.agnus.blitter.set_dma_enabled(true);
    machine.memory_bus.agnus.blitter.trigger_blit(0x0048);
    machine.memory_bus.agnus.hpos = 0x3F;
    let mut transferred_words = 0;
    let mut free_cycles_while_busy = 0;
    for _ in 0..64 {
        let before = machine.memory_bus.agnus.blitter.bltdpt;
        machine.step_subsystems_cck();
        let transferred = machine.memory_bus.agnus.blitter.bltdpt != before;
        if transferred {
            transferred_words += 1;
            assert_eq!(machine.memory_bus.read_chip_word_debug(before), 0xFFFF);
            assert!(machine.memory_bus.is_chip_ram_blocked());
            assert_eq!(
                machine.memory_bus.storage_cpu_bus().read_word(0x1000),
                BusResult::WaitState
            );
        } else {
            assert!(!machine.memory_bus.is_chip_ram_blocked());
            assert!(matches!(
                machine.memory_bus.storage_cpu_bus().read_word(0x1000),
                BusResult::Ready(_)
            ));
            free_cycles_while_busy += usize::from(machine.memory_bus.agnus.blitter.is_busy);
        }
        if !machine.memory_bus.agnus.blitter.is_busy {
            break;
        }
    }
    assert!(!machine.memory_bus.agnus.blitter.is_busy);
    assert_eq!(transferred_words, 8);
    assert!(free_cycles_while_busy > 0);
}

#[test]
fn test_cpu_three_cycle_starvation_yield_integration() {
    let mut machine = A500Machine::new(A500Config::default());
    machine.reset();
    machine.set_boot_overlay(false);

    // Enable DMA + Normal Blitter (BLTPRI == 0): DMAEN (bit 9) | BLTEN (bit 6)
    machine
        .memory_bus
        .agnus
        .dma
        .write_dmacon(0x8000 | 0x0200 | 0x0040);
    // Three real source reads per word keep a pending request across CPU yield.
    machine.memory_bus.agnus.blitter.bltcon0 = 0x0E00;
    machine.memory_bus.agnus.blitter.set_dma_enabled(true);
    machine.memory_bus.agnus.blitter.trigger_blit(0x0048);
    let (agnus, _, mut chip_ram) = machine.memory_bus.dma_parts();
    agnus.blitter.step_cck(&mut chip_ram, false);
    machine.memory_bus.agnus.hpos = 50;

    // Cycles 1..3: Blitter takes the bus, starving the CPU
    for i in 1..=3 {
        machine.step_subsystems_cck();
        assert!(machine.memory_bus.is_chip_ram_blocked());
        assert_eq!(
            machine.memory_bus.cpu_bus().read_word(0x001000),
            BusResult::WaitState
        );
        assert_eq!(machine.memory_bus.agnus.dma.cpu_starvation_counter, i);
    }

    // Cycle 4: Agnus 3-cycle CPU Starvation Yield!
    // Arbiter forces Blitter to yield 1 cycle to CPU!
    machine.step_subsystems_cck();
    assert!(!machine.memory_bus.is_chip_ram_blocked());
    assert_eq!(machine.memory_bus.agnus.dma.cpu_starvation_counter, 0);
    assert!(matches!(
        machine.memory_bus.cpu_bus().read_word(0x001000),
        BusResult::Ready(_)
    ));
}

#[test]
fn blitter_does_not_yield_for_stopped_cpu_or_private_memory_traffic() {
    let mut machine = A500Machine::new(A500Config::expanded_power_user(config::VideoStandard::Pal));
    machine.cpu.state.set_stopped(true);
    machine.set_boot_overlay(false);
    machine.memory_bus.agnus.hpos = 0x3f;
    machine.memory_bus.agnus.dma.write_dmacon(0x8240);
    machine.memory_bus.agnus.blitter.bltcon0 = 0x0e00;
    machine.memory_bus.agnus.blitter.set_dma_enabled(true);
    machine.memory_bus.agnus.blitter.trigger_blit(0x0048);
    let (agnus, _, mut chip_ram) = machine.memory_bus.dma_parts();
    agnus.blitter.step_cck(&mut chip_ram, false);
    for _ in 0..12 {
        machine.step_cck();
        assert!(machine.memory_bus.is_chip_ram_blocked());
        assert!(matches!(
            machine.memory_bus.cpu_bus().read_word(0x200000),
            BusResult::Ready(_)
        ));
        assert!(!machine.memory_bus.agnus.dma.cpu_request_pending);
        assert_eq!(machine.memory_bus.agnus.dma.cpu_starvation_counter, 0);
    }
    assert_eq!(machine.memory_bus.agnus.blitter.bltapt, 8);
    assert_eq!(machine.memory_bus.agnus.blitter.bltbpt, 8);
    assert_eq!(machine.memory_bus.agnus.blitter.bltcpt, 8);
}
