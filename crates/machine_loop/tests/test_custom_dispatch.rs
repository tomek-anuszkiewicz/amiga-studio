#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::{custom_reg, A500Config, VideoStandard};
use machine_loop::{A500Machine, A500State};

fn idle_machine() -> A500Machine {
    let mut machine = A500Machine::new(A500Config::bare_512k(VideoStandard::Pal));
    machine.cpu.state.set_stopped(true);
    machine
}

#[test]
fn palette_write_waits_for_next_custom_chip_step() {
    let mut machine = A500Machine::new(A500Config::bare_512k(VideoStandard::Pal));
    machine.cpu.state.set_stopped(true);
    machine
        .memory_bus
        .write_custom_word(custom_reg::denise::REGISTER_COLOR00, 0x0abc);
    assert_eq!(
        machine.memory_bus.denise.color[0], 0,
        "pending palette must remain invisible"
    );
    machine.step_cck();
    assert_eq!(machine.memory_bus.denise.color[0], 0x0abc);
}

#[test]
fn every_simultaneously_matured_paula_write_is_applied() {
    let mut machine = A500Machine::new(A500Config::bare_512k(VideoStandard::Pal));
    machine.cpu.state.set_stopped(true);
    for (offset, value) in [
        (custom_reg::paula::REGISTER_AUD0LEN, 10),
        (custom_reg::paula::REGISTER_AUD0PER, 100),
        (custom_reg::paula::REGISTER_AUD0VOL, 20),
        (custom_reg::paula::REGISTER_AUD1LEN, 11),
        (custom_reg::paula::REGISTER_AUD1PER, 101),
        (custom_reg::paula::REGISTER_AUD1VOL, 21),
        (custom_reg::paula::REGISTER_AUD2LEN, 12),
        (custom_reg::paula::REGISTER_AUD2PER, 102),
        (custom_reg::paula::REGISTER_POTGO, 0xabcd),
    ] {
        machine.memory_bus.write_custom_word(offset, value);
    }
    machine.step_cycles(2);
    assert_eq!(
        machine.memory_bus.paula.potgo, 0xabcd,
        "ninth due event must be applied"
    );
}

#[test]
fn concrete_setters_delay_controls_and_reads_do_not_flush_pending_changes() {
    let mut machine = idle_machine();
    assert!(machine.memory_bus.agnus.set_dmacon(0x8200));
    assert!(machine.memory_bus.denise.set_bplcon0(0x1000));
    assert!(machine.memory_bus.paula.set_intena(0xc020));
    for _ in 0..2 {
        assert_eq!(
            machine
                .memory_bus
                .read_custom_word(custom_reg::agnus::REGISTER_DMACONR)
                & 0x200,
            0
        );
        assert_eq!(
            machine
                .memory_bus
                .read_custom_word(custom_reg::paula::REGISTER_INTENAR),
            0
        );
        assert_eq!(
            machine
                .memory_bus
                .read_custom_word(custom_reg::denise::REGISTER_BPLCON0),
            0xffff
        );
    }
    assert_eq!(machine.memory_bus.denise.bplcon0.value(), 0);
    machine.step_cck();
    assert_eq!(machine.memory_bus.denise.bplcon0.value(), 0x1000);
    assert_eq!(
        machine
            .memory_bus
            .read_custom_word(custom_reg::paula::REGISTER_INTENAR),
        0x4020
    );
    assert_eq!(
        machine
            .memory_bus
            .read_custom_word(custom_reg::agnus::REGISTER_DMACONR)
            & 0x200,
        0
    );
    machine.step_cck();
    assert_eq!(
        machine
            .memory_bus
            .read_custom_word(custom_reg::agnus::REGISTER_DMACONR)
            & 0x200,
        0x200
    );
    assert_eq!(
        machine
            .memory_bus
            .read_custom_word(custom_reg::denise::REGISTER_BPLCON0),
        0xffff
    );
}

#[test]
fn address_strobes_act_immediately_without_register_queue_entries() {
    let mut machine = idle_machine();
    machine.memory_bus.agnus.copper.cop1lc = 0x2000;
    machine.memory_bus.agnus.copper.cop2lc = 0x3000;
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_COPJMP1, 0xffff));
    assert_eq!(machine.memory_bus.agnus.copper.cop_pc, 0x2000);
    assert_eq!(
        machine
            .memory_bus
            .read_custom_word(custom_reg::agnus::REGISTER_COPJMP2),
        0xffff
    );
    assert_eq!(machine.memory_bus.agnus.copper.cop_pc, 0x3000);
    assert!(machine.memory_bus.agnus.mutations.is_empty());

    for offset in [
        custom_reg::denise::REGISTER_STREQU,
        custom_reg::denise::REGISTER_STRVBL,
        custom_reg::denise::REGISTER_STRHOR,
        custom_reg::denise::REGISTER_STRLONG,
    ] {
        assert!(machine.memory_bus.write_custom_word(offset, 0x1234));
    }
    assert!(machine.memory_bus.denise.mutations.is_empty());
    assert!(machine.memory_bus.paula.mutations.is_empty());
    assert!(machine.memory_bus.denise.sync.long_line);
    assert_eq!(machine.memory_bus.paula.sync.cck_since_horizontal, 0);
    assert_eq!(machine.memory_bus.denise.bplcon0.value(), 0);
    assert_eq!(machine.memory_bus.paula.dma_enables, 0);
}

#[test]
fn shared_queue_overflow_is_fatal_before_either_recipient_changes() {
    let offsets = [0x096u16, 0x100, 0x08e, 0x090]
        .into_iter()
        .chain((0..8).flat_map(|sprite| [0x140 + sprite * 8, 0x142 + sprite * 8]));
    for offset in offsets {
        for full_first in [true, false] {
            for byte in [true, false] {
                let mut machine = idle_machine();
                machine.memory_bus.agnus.hpos = 0x3f;
                if full_first {
                    for value in 0..agnus::Agnus::MUTATION_CAPACITY as u16 {
                        assert!(machine.memory_bus.agnus.set_bltadat(value));
                    }
                } else if offset == 0x096 {
                    for _ in 0..machine_loop::paula::Paula::MUTATION_CAPACITY {
                        assert!(machine.memory_bus.paula.set_serdat(0));
                    }
                } else {
                    for _ in 0..machine_loop::denise::Denise::MUTATION_CAPACITY {
                        assert!(machine.memory_bus.denise.set_bpldat(0, 0));
                    }
                }
                let agnus = machine.memory_bus.agnus.mutations.pending().to_vec();
                let denise = machine.memory_bus.denise.mutations.pending().to_vec();
                let paula = machine.memory_bus.paula.mutations.pending().to_vec();
                let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if byte {
                        machine
                            .memory_bus
                            .cpu_bus()
                            .write_byte(0xdff000 + u32::from(offset), 0x82);
                    } else {
                        machine
                            .memory_bus
                            .cpu_bus()
                            .write_word(0xdff000 + u32::from(offset), 0x8200);
                    }
                }))
                .unwrap_err();
                let message = error.downcast_ref::<String>().unwrap();
                assert!(message.contains("Mutation queue overflow"), "{message}");
                assert!(!message.contains("queue="), "{message}");
                assert!(!message.contains("producer="), "{message}");
                let capacity = if !full_first && offset == 0x096 {
                    32
                } else {
                    64
                };
                let delay = match offset {
                    0x096 => 2,
                    0x100 | 0x08e | 0x090 if full_first => 4,
                    _ => 1,
                };
                let value = if byte { 0x8282 } else { 0x8200 };
                assert!(
                    message.contains(&format!("capacity={capacity}, occupancy={capacity},")),
                    "{message}"
                );
                assert!(
                    message.contains(&format!("register=${offset:04X}, value=${value:04X},")),
                    "{message}"
                );
                assert!(
                    message.contains(&format!("delay={delay}, mode=Pipeline, site=")),
                    "{message}"
                );
                let site = message.split_once("site=").unwrap().1;
                let (path, position) = site.rsplit_once(".rs:").unwrap();
                let (line, column) = position.split_once(':').unwrap();
                assert!(!path.is_empty(), "{message}");
                assert!(line.parse::<std::num::NonZeroU32>().is_ok(), "{message}");
                assert!(column.parse::<std::num::NonZeroU32>().is_ok(), "{message}");
                assert_eq!(machine.memory_bus.agnus.mutations.pending(), agnus);
                assert_eq!(machine.memory_bus.denise.mutations.pending(), denise);
                assert_eq!(machine.memory_bus.paula.mutations.pending(), paula);
                assert_eq!(machine.memory_bus.agnus.dma.dmacon, 0);
            }
        }
    }
}

#[test]
fn full_capacity_register_replay_does_not_block_interrupt_pins() {
    let mut machine = idle_machine();
    for value in 0..agnus::Agnus::MUTATION_CAPACITY as u16 {
        assert!(machine.memory_bus.agnus.set_bltadat(value));
        assert!(machine.memory_bus.denise.set_bpldat(0, value));
    }
    machine.cck = machine.cck.wrapping_add(1);
    let agnus_due = machine
        .memory_bus
        .agnus
        .step_cck(&mut machine.memory_bus.memory.chip_ram_for_dma());
    let denise_due = machine.memory_bus.denise.step_cck();
    assert_eq!(agnus_due.len(), agnus::Agnus::MUTATION_CAPACITY);
    assert_eq!(denise_due.len(), denise::Denise::MUTATION_CAPACITY);
    for (value, entry) in agnus_due.iter().copied().enumerate() {
        assert_eq!(entry, (custom_reg::agnus::REGISTER_BLTADAT, value as u16));
    }
    assert_eq!(machine.memory_bus.denise.bpldat[0], 63);
    assert_eq!(machine.memory_bus.denise.bpldat_pipe[0], 63);
    assert!(machine.memory_bus.denise.bpl_armed);
    // Period writes fill the queue without starting a manual audio interrupt.
    assert!(machine.memory_bus.paula.set_intreq(0x2008));
    for value in 0..paula::Paula::MUTATION_CAPACITY as u16 - 1 {
        assert!(machine.memory_bus.paula.set_audper(0, value));
    }
    let mut overflow = machine.memory_bus.paula.clone();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        overflow.set_serdat(0x1234);
    }))
    .is_err());
    assert_eq!(
        overflow.mutations.pending(),
        machine.memory_bus.paula.mutations.pending()
    );
    machine.memory_bus.paula.pins.int2_high = false;
    machine.memory_bus.paula.pins.int6_high = false;
    assert_eq!(
        machine.memory_bus.paula.mutations.len(),
        paula::Paula::MUTATION_CAPACITY
    );
    assert_eq!(machine.memory_bus.paula.intreqr(), 0);
    let due = machine.memory_bus.paula.step_cck();
    assert_eq!(due.len(), paula::Paula::MUTATION_CAPACITY);
    assert_eq!(
        machine.memory_bus.paula.intreqr(),
        0x2008,
        "delivered input sampling follows due register commitment"
    );
    assert!(machine.memory_bus.paula.mutations.is_empty());
    assert_eq!(machine.memory_bus.paula.step_cck().len(), 0);
}

#[test]
fn interrupt_input_levels_are_sampled_after_cpu_acknowledgments() {
    let mut machine = idle_machine();
    machine
        .memory_bus
        .paula
        .receive_interrupt_pins(false, true, false);
    assert!(machine.memory_bus.paula.set_intreq(0x0008));
    assert_eq!(machine.memory_bus.paula.mutations.len(), 1);
    assert_eq!(
        machine.memory_bus.paula.intreqr(),
        0,
        "pin capture is not register commitment"
    );
    machine.memory_bus.paula.step_cck();
    assert_eq!(
        machine.memory_bus.paula.intreqr(),
        0x2008,
        "held inputs win this CCK sampling phase"
    );
    machine
        .memory_bus
        .paula
        .receive_interrupt_pins(true, true, true);
    machine.memory_bus.paula.step_cck();
    assert_eq!(
        machine.memory_bus.paula.intreqr(),
        0x2008,
        "release does not acknowledge the latch"
    );
    assert!(machine.memory_bus.paula.set_intreq(0x0008));
    machine.memory_bus.paula.step_cck();
    assert_eq!(machine.memory_bus.paula.intreqr(), 0x2000);
}

#[test]
fn copper_and_cpu_shared_writes_start_from_the_same_receiver_boundary() {
    let mut copper = idle_machine();
    copper.set_boot_overlay(false);
    for (index, word) in [0x0100_u16, 0x1000, 0xffff, 0xfffe].into_iter().enumerate() {
        copper
            .memory_bus
            .memory
            .write_word_debug(0x2000 + index as u32 * 2, word);
    }
    assert!(copper.memory_bus.agnus.set_cop1lcl(0x2000));
    assert!(copper
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8280));
    copper.step_cycles(2);
    copper.memory_bus.agnus.strobe_copjmp1();
    let mut issued = false;
    for _ in 0..24 {
        copper.step_cck();
        if copper
            .memory_bus
            .agnus
            .mutations
            .pending()
            .iter()
            .any(|m| m.reg_offset == custom_reg::agnus::REGISTER_BPLCON0)
        {
            issued = true;
            break;
        }
    }
    assert!(issued, "authored Copper MOVE was not issued");
    assert_eq!(copper.memory_bus.agnus.dma.bplcon0, 0);
    assert_eq!(copper.memory_bus.denise.bplcon0.value(), 0);
    let mut cpu_bus = idle_machine();
    assert!(cpu_bus
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_BPLCON0, 0x1000));
    for step in 1..=4 {
        copper.step_cck();
        cpu_bus.step_cck();
        assert_eq!(
            copper.memory_bus.agnus.dma.bplcon0, cpu_bus.memory_bus.agnus.dma.bplcon0,
            "Agnus step {step}"
        );
        assert_eq!(
            copper.memory_bus.denise.bplcon0.value(),
            cpu_bus.memory_bus.denise.bplcon0.value(),
            "Denise step {step}"
        );
        assert_eq!(copper.memory_bus.denise.bplcon0.value(), 0x1000);
        assert_eq!(
            copper.memory_bus.agnus.dma.bplcon0,
            if step == 4 { 0x1000 } else { 0 }
        );
    }
}

#[test]
fn pending_registers_and_unconsumed_bus_outputs_resume_after_serialization() {
    let mut machine = idle_machine();
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_BPLCON0, 0x1000));
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8200));
    assert!(machine.memory_bus.denise.set_color(2, 0x0abc));
    assert!(machine.memory_bus.paula.set_adkcon(0x8001));
    machine.memory_bus.paula.pins.int2_high = false;
    machine.memory_bus.agnus.pending_copper_write =
        Some((custom_reg::denise::REGISTER_COLOR03, 0x123));
    machine.memory_bus.agnus.pending_bpl_dma = Some((0, 0x4567));
    let json = serde_json::to_string(&machine.save_state()).unwrap();
    let state = serde_json::from_str::<A500State>(&json).unwrap();
    let mut restored = idle_machine();
    restored.load_state(&state);
    assert!(machine.save_state() == restored.save_state());
    for step in 1..=5 {
        machine.step_cck();
        restored.step_cck();
        assert!(
            machine.save_state() == restored.save_state(),
            "continuation step {step}"
        );
        assert_eq!(
            restored.memory_bus.denise.color[3],
            if step >= 2 { 0x123 } else { 0 }
        );
        assert_eq!(
            restored.memory_bus.denise.bpldat[0],
            if step >= 2 { 0x4567 } else { 0 }
        );
    }
}

#[test]
fn authored_cpu_byte_write_propagates_once_while_dma_competes_for_chip_ram() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = A500Machine::new(A500Config::bare_512k(standard));
        machine.set_boot_overlay(false);
        // MOVE.B #$5A,$DFF181; STOP #$2700. No firmware or disk media.
        for (index, word) in [0x13fc_u16, 0x005a, 0x00df, 0xf181, 0x4e72, 0x2700]
            .into_iter()
            .enumerate()
        {
            machine
                .memory_bus
                .memory
                .write_word_debug(0x1000 + index as u32 * 2, word);
        }
        machine.cpu.state.set_stopped(true);
        assert!(machine
            .memory_bus
            .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8300));
        assert!(machine
            .memory_bus
            .write_custom_word(custom_reg::agnus::REGISTER_BPLCON0, 0x6000));
        machine.step_cycles(4);
        machine.memory_bus.agnus.hpos = 0x36;
        machine.memory_bus.agnus.vpos = 100;
        machine.set_pc_and_prime_prefetch(0x1000);
        machine.cpu.state.set_stopped(false);
        machine.cpu.state.set_sr(0x2700);
        let mut accepted = 0;
        let mut blocked = false;
        for _ in 0..400 {
            machine.step_cck();
            blocked |= machine.memory_bus.memory.chip_ram_blocked;
            if machine
                .memory_bus
                .denise
                .mutations
                .pending()
                .iter()
                .any(|m| m.reg_offset == custom_reg::denise::REGISTER_COLOR00)
            {
                accepted += 1;
                assert_eq!(machine.memory_bus.denise.color[0], 0);
            }
            if machine.cpu.state.is_stopped() {
                break;
            }
        }
        assert!(blocked, "active DMA did not compete for Chip RAM");
        assert!(machine.cpu.state.is_stopped());
        assert_eq!(
            accepted, 1,
            "one accepted CPU transfer inserts one palette event"
        );
        assert_eq!(machine.memory_bus.denise.color[0], 0x0a5a);
    }
}

#[test]
fn dma_disable_retains_accepted_bitplane_word_and_enable_restores_fetches() {
    let mut machine = idle_machine();
    machine.set_boot_overlay(false);
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_BPLCON0, 0x1000));
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8300));
    machine.step_cycles(4);
    machine.memory_bus.memory.write_word_debug(0x2000, 0xabcd);
    machine.memory_bus.memory.write_word_debug(0x2002, 0x5678);
    machine.memory_bus.agnus.bplpt[0] = 0x2000;
    machine.memory_bus.agnus.vpos = 100;
    machine.memory_bus.agnus.hpos = 0x3e;
    machine.step_cck();
    assert!(machine.memory_bus.memory.chip_ram_blocked);
    assert_eq!(machine.memory_bus.agnus.bplpt[0], 0x2002);
    assert_eq!(machine.memory_bus.denise.bpldat[0], 0);
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x0100));
    machine.step_cck();
    assert_eq!(
        machine.memory_bus.denise.bpldat[0], 0xabcd,
        "accepted data survives a pending DMA disable"
    );
    assert_eq!(machine.memory_bus.agnus.dma.dmacon & 0x100, 0x100);
    machine.step_cck();
    assert_eq!(machine.memory_bus.agnus.dma.dmacon & 0x100, 0);
    machine.memory_bus.agnus.hpos = 0x3e;
    machine.step_cck();
    assert_eq!(machine.memory_bus.agnus.bplpt[0], 0x2002);
    assert!(!machine.memory_bus.memory.chip_ram_blocked);
    assert!(machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8100));
    machine.step_cycles(2);
    machine.memory_bus.agnus.hpos = 0x3e;
    machine.step_cck();
    assert_eq!(machine.memory_bus.agnus.bplpt[0], 0x2004);
    assert_eq!(machine.memory_bus.denise.bpldat[0], 0xabcd);
    machine.step_cck();
    assert_eq!(machine.memory_bus.denise.bpldat[0], 0x5678);
}

#[test]
fn blitter_restart_and_control_data_changes_apply_at_their_own_commit_boundaries() {
    let mut machine = idle_machine();
    let previous_data = machine.memory_bus.agnus.blitter.bltadat;
    assert!(machine.memory_bus.agnus.set_bltcon0(0x09f0));
    assert!(machine.memory_bus.agnus.set_bltadat(0x1234));
    assert!(machine.memory_bus.agnus.set_bltsize(0x41));
    assert!(!machine.memory_bus.agnus.blitter.is_busy);
    assert_eq!(machine.memory_bus.agnus.blitter.bltadat, previous_data);
    assert_eq!(machine.memory_bus.agnus.blitter.bltcon0, 0);
    machine.step_cck();
    assert!(machine.memory_bus.agnus.blitter.is_busy);
    assert_eq!(machine.memory_bus.agnus.blitter.bltadat, 0x1234);
    assert_eq!(machine.memory_bus.agnus.blitter.bltcon0, 0x09f0);
    assert!(machine.memory_bus.agnus.set_bltadat(0x5678));
    machine.step_cck();
    assert_eq!(machine.memory_bus.agnus.blitter.bltcon0, 0x09f0);
    assert_eq!(machine.memory_bus.agnus.blitter.bltadat, 0x5678);
    assert!(machine.memory_bus.agnus.set_bltsize(0x82));
    let active_size = machine.memory_bus.agnus.blitter.bltsize;
    assert_eq!(active_size, 0x41);
    machine.step_cck();
    assert_eq!(machine.memory_bus.agnus.blitter.bltsize, 0x82);
    assert!(machine.memory_bus.agnus.blitter.is_busy);
}
