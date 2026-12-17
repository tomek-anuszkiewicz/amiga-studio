#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::{custom_reg, A500Config, VideoStandard};
use machine_loop::{A500Machine, A500State};

fn idle(standard: VideoStandard) -> A500Machine {
    let mut machine = A500Machine::new(A500Config::bare_512k(standard));
    machine.cpu.state.set_stopped(true);
    machine
}

fn disk_word(machine: &mut A500Machine, word: u16) {
    for bit in (0..16).rev() {
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            word & (1 << bit) == 0,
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
fn disk_request_crosses_dmal_before_the_granted_ram_transfer() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        for start_line in [0, 12, 100] {
            let mut machine = idle(standard);
            machine.memory_bus.agnus.hpos = 150;
            machine.memory_bus.agnus.vpos = start_line;
            machine.memory_bus.agnus.dskpt = 0x2000;
            machine.memory_bus.agnus.dma.write_dmacon(0x8210);
            assert!(machine.memory_bus.paula.set_dmacon(0x8210));
            assert!(machine.memory_bus.paula.set_adkcon(0x8500));
            assert!(machine.memory_bus.paula.set_dsklen(0x8002));
            assert!(machine.memory_bus.paula.set_intena(0xc002));
            machine.step_cycles(3);
            assert!(machine.memory_bus.paula.set_dsklen(0x8002));
            machine.step_cck();
            disk_word(&mut machine, 0x4489);
            disk_word(&mut machine, 0x5a42);
            assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 1);
            while machine.memory_bus.agnus.hpos != 10 {
                machine.step_cck();
            }
            assert_eq!(
                machine.memory_bus.agnus.disk_dma_requests,
                [false, false, true]
            );
            assert_eq!(machine.memory_bus.agnus.dskpt, 0x2000);
            machine.step_cck();
            assert_eq!(machine.memory_bus.agnus.hpos, 11);
            assert_eq!(machine.memory_bus.agnus.dskpt, 0x2002);
            assert_eq!(
                machine.memory_bus.memory.read_chip_word_debug(0x2000),
                0x5a42
            );
            assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 0);
            assert!(machine.memory_bus.paula.dma_active);
            assert_eq!(machine.memory_bus.paula.intreqr() & 2, 0);
            assert_eq!(machine.cpu.state.ipl(), 0);
            machine.step_cck();
            assert!(machine
                .memory_bus
                .agnus
                .disk_dma_requests
                .iter()
                .all(|request| !request));
            assert_eq!(machine.memory_bus.agnus.dskpt, 0x2002);
            // The idle connector supplies the last word after the first grant.
            for _ in 0..112 {
                machine.step_cck();
                if !machine.memory_bus.paula.dma_active {
                    break;
                }
            }
            assert!(!machine.memory_bus.paula.dma_active);
            assert_eq!(machine.memory_bus.paula.disk.irq_pending & 2, 0);
            assert_eq!(machine.memory_bus.paula.intreqr() & 2, 2);
            assert_eq!(machine.cpu.state.ipl(), 1);
            assert_eq!(machine.memory_bus.agnus.dskpt, 0x2002);
        }
    }
}

#[test]
fn disk_and_audio_interrupt_events_reach_cpu_ipl_in_the_same_cck_once() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        let mask = 0x1000 | 0x0002 | 0x0780;
        assert!(machine.memory_bus.paula.set_intena(0xc000 | mask));
        assert!(machine.memory_bus.paula.set_intreq(mask));
        machine.memory_bus.paula.disk.irq_pending = 0x1000 | 0x0002;
        for ch in 0..4 {
            machine.memory_bus.paula.audio.channels[ch].irq_pending = true;
        }

        // Internal source pulses follow the due clear and precede IPL delivery.
        machine.step_subsystems_cck();
        assert_eq!(machine.memory_bus.paula.interrupts.intreq & mask, mask);
        assert_eq!(machine.cpu.state.ipl(), 5);
        assert_eq!(machine.memory_bus.paula.disk.irq_pending & 0x1000, 0);
        assert_eq!(machine.memory_bus.paula.disk.irq_pending & 0x0002, 0);
        for channel in &machine.memory_bus.paula.audio.channels {
            assert!(!channel.irq_pending);
        }

        assert!(machine.memory_bus.paula.set_intreq(mask));
        machine.step_subsystems_cck();
        assert_eq!(machine.memory_bus.paula.interrupts.intreq & mask, 0);
        assert_eq!(machine.cpu.state.ipl(), 0);
    }
}

#[test]
fn disconnected_serial_port_preserves_uart_and_ciab_register_logic() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        assert_eq!(machine.memory_bus.paula.serdatr(), 0x3800);
        assert!(machine.memory_bus.paula.set_serdat(0x0155));
        assert!(machine.memory_bus.paula.set_serper(0x802a));
        assert!(machine.memory_bus.cia_b.set_ddra(0xc0));
        assert!(machine.memory_bus.cia_b.set_pra(0x80));
        machine.step_cycles(6);
        assert_eq!(machine.memory_bus.paula.serial_port.serdat, 0x0155);
        assert_eq!(machine.memory_bus.paula.serial_port.serper, 0x802a);
        assert_eq!(
            machine.memory_bus.paula.serdatr(),
            0x2800,
            "The holding word moved to the active shifter; TBE and idle RXD are high"
        );
        assert_eq!(machine.memory_bus.paula.interrupts.intreq & 1, 1);
        assert_eq!(machine.memory_bus.cia_b.pra() & 0xf8, 0xb8);
        assert!(machine.memory_bus.cia_b.set_pra(0x40));
        machine.step_cycles(6);
        assert_eq!(machine.memory_bus.cia_b.pra() & 0xf8, 0x78);
        assert_eq!(
            machine.memory_bus.paula.serdatr(),
            0x2800,
            "RTS/DTR do not feed back into RXD"
        );

        machine.reset_warm();
        assert_eq!(machine.memory_bus.paula.serdatr(), 0x3800);
        assert_eq!(machine.memory_bus.paula.serial_port.serdat, 0);
        assert_eq!(machine.memory_bus.paula.serial_port.serper, 0);
        assert_eq!(machine.memory_bus.cia_b.pra() & 0x38, 0x38);
    }
}

#[test]
fn ciab_shared_port_and_serial_lines_resolve_both_drivers_before_delivery() {
    // HRM Appendix F connects CIA-B PA0/SP and PA1/CNT on the motherboard.
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        for (sp_high, cnt_high, expected) in [
            (false, true, 0x02),
            (true, false, 0x01),
            (false, false, 0x00),
        ] {
            let mut machine = idle(standard);
            machine.memory_bus.cia_b.cra = 0x40; // Serial output mode; Port A remains input.
            machine.memory_bus.cia_b.pins.sp_output_high = sp_high;
            machine.memory_bus.cia_b.pins.cnt_output_high = cnt_high;
            machine.step_cck();
            assert_eq!(
                machine.memory_bus.cia_b.pra() & 0x03,
                0x03,
                "still in flight"
            );

            let json = serde_json::to_string(&machine.save_state()).unwrap();
            let state = serde_json::from_str::<A500State>(&json).unwrap();
            let mut restored = idle(standard);
            restored.load_state(&state);
            for target in [&mut machine, &mut restored] {
                // Changing a source after capture cannot replace its incoming level.
                target.memory_bus.cia_b.pins.sp_output_high = true;
                target.memory_bus.cia_b.pins.cnt_output_high = true;
                target.step_cck();
                assert_eq!(target.memory_bus.cia_b.pra() & 0x03, expected);
                assert_eq!(target.memory_bus.cia_b.pins.sp_input_high, sp_high);
                assert_eq!(target.memory_bus.cia_b.pins.cnt_input_high, cnt_high);
                target.step_cck();
                assert_eq!(target.memory_bus.cia_b.pra() & 0x03, 0x03);
            }
            assert_eq!(machine.save_state(), restored.save_state());

            // Port A can also drive the shared lines while serial pins are inputs.
            machine.memory_bus.cia_b.cra = 0;
            machine.memory_bus.cia_b.ddra = 0x03;
            machine.memory_bus.cia_b.pra = expected;
            machine.step_cycles(2);
            assert_eq!(machine.memory_bus.cia_b.pins.sp_input_high, sp_high);
            assert_eq!(machine.memory_bus.cia_b.pins.cnt_input_high, cnt_high);

            // Disabled serial outputs cannot hold the released lines low.
            machine.memory_bus.cia_b.ddra = 0;
            machine.memory_bus.cia_b.pins.sp_output_high = false;
            machine.memory_bus.cia_b.pins.cnt_output_high = false;
            machine.step_cycles(2);
            assert_eq!(machine.memory_bus.cia_b.pra() & 0x03, 0x03);
            assert!(machine.memory_bus.cia_b.pins.sp_input_high);
            assert!(machine.memory_bus.cia_b.pins.cnt_input_high);
            machine.reset_warm();
            assert_eq!(machine.memory_bus.cia_b.pra(), 0xff);
            assert!(machine.memory_bus.cia_b.pins.sp_input_high);
            assert!(machine.memory_bus.cia_b.pins.cnt_input_high);
        }
    }
}

#[test]
fn keyboard_queue_does_not_bypass_serial_input_pins() {
    let mut machine = A500Machine::new(A500Config::bare_512k(VideoStandard::Pal));
    machine.keyboard.enqueue_scancode(0x40);
    machine.step_cck();
    assert_eq!(
        machine.memory_bus.cia_a.sdr(),
        0,
        "a queued device byte is not eight sampled CNT edges"
    );
}

#[test]
fn current_game_port_levels_and_captured_signals_resume_at_their_input_phases() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        machine.keyboard.pins.data_high = false;
        machine.keyboard.pins.clock_high = false;
        machine.game_ports.apply_mouse_delta(0, 1, -1);
        machine
            .game_ports
            .set_joystick(1, [true, false, false, true, false, false]);
        // Supply the bit that the active producer emits before the capture phase.
        machine.memory_bus.paula.sync.dmal_frame = 1 << 3;
        machine.floppy.drive_mut(0).selected = true;
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            machine.floppy.pins.read_data_high,
            false,
        );
        machine.step_cck();
        // Independent inputs are current; keyboard and DMAL outputs remain in flight.
        assert!(machine.memory_bus.cia_a.pins.sp_input_high);
        assert!(machine.memory_bus.cia_a.pins.cnt_input_high);
        assert_ne!(
            machine.memory_bus.cia_a.pra() & 0x10,
            0,
            "drive status is in flight"
        );
        assert!(
            machine.memory_bus.cia_b.pins.flag_high,
            "INDEX is in flight"
        );
        assert!(!machine.memory_bus.agnus.pins.dmal_input_high);
        assert_eq!(
            machine.memory_bus.denise.pins.game_port_inputs,
            [0x09, 0x06]
        );
        assert!(
            !machine
                .memory_bus
                .cia_a
                .pins
                .incoming
                .as_ref()
                .unwrap()
                .sp_high
        );
        assert_eq!(machine.memory_bus.agnus.pins.incoming_dmal_high, Some(true));
        assert_eq!(machine.memory_bus.paula.serdatr() & 0x0800, 0x0800);
        let json = serde_json::to_string(&machine.save_state()).unwrap();
        let state = serde_json::from_str::<A500State>(&json).unwrap();
        let mut restored = idle(standard);
        restored.load_state(&state);
        assert_eq!(
            restored.keyboard_reset_asserted,
            machine.keyboard_reset_asserted
        );
        assert!(
            restored.memory_bus.cia_a.pins.sp_input_high,
            "load must not deliver"
        );
        for target in [&mut machine, &mut restored] {
            // Change the source after capture. The pending delivery must retain its values.
            target.keyboard.pins.data_high = true;
            target.memory_bus.paula.sync.dmal_frame = 0;
            target.game_ports.apply_mouse_delta(0, -1, -1);
            target
                .game_ports
                .set_joystick(1, [false, true, false, true, false, false]);
            target.floppy.drive_mut(0).selected = false;
            target.floppy.publish_disk_signals(
                floppy::DiskSignalSource::ExternalConnector,
                target.floppy.pins.read_data_high,
                true,
            );
            target.step_cck();
            assert!(!target.memory_bus.cia_a.pins.sp_input_high);
            assert!(!target.memory_bus.cia_a.pins.cnt_input_high);
            assert_eq!(target.memory_bus.cia_a.pra() & 0x10, 0);
            assert!(!target.memory_bus.cia_b.pins.flag_high);
            assert_eq!(target.memory_bus.cia_b.icr_debug() & 0x10, 0x10);
            assert!(target.memory_bus.agnus.pins.dmal_input_high);
            assert_eq!(target.memory_bus.denise.pins.game_port_inputs, [0x0a, 0x05]);
            assert_eq!(target.memory_bus.cia_b.pra() & 0x38, 0x38);
            assert_eq!(target.memory_bus.paula.serdatr() & 0x0800, 0x0800);
            assert_eq!(
                target.memory_bus.cia_a.sdr(),
                0,
                "serial receiver work is deferred"
            );
        }
        assert!(machine.save_state() == restored.save_state());
        machine.step_cck();
        restored.step_cck();
        assert!(machine.memory_bus.cia_a.pins.sp_input_high);
        assert_ne!(machine.memory_bus.cia_a.pra() & 0x10, 0);
        assert!(machine.memory_bus.cia_b.pins.flag_high);
        assert!(!machine.memory_bus.agnus.pins.dmal_input_high);
        assert!(machine.save_state() == restored.save_state());
    }
}

#[test]
fn disconnected_parallel_inputs_preserve_cia_ports_and_index() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        machine.memory_bus.cia_a.set_prb(0xa5);
        machine.step_cycles(3);
        assert_eq!(
            machine.memory_bus.cia_a.prb, 0xa5,
            "input levels preserve the output latch"
        );
        assert_eq!(machine.memory_bus.cia_a.prb(), 0xff);
        assert_eq!(machine.memory_bus.cia_b.pra() & 7, 7);
        assert!(machine.memory_bus.cia_a.pins.flag_high);
        assert!(machine.memory_bus.cia_b.pins.sp_input_high);
        assert!(machine.memory_bus.cia_b.pins.cnt_input_high);
        machine.memory_bus.cia_a.set_ddrb(0xff);
        machine.memory_bus.cia_b.set_ddra(3);
        machine.memory_bus.cia_b.set_pra(1);
        machine.step_cycles(6);
        assert_eq!(machine.memory_bus.cia_a.prb(), 0xa5);
        assert!(machine.memory_bus.cia_b.pins.sp_input_high);
        assert!(!machine.memory_bus.cia_b.pins.cnt_input_high);

        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            machine.floppy.pins.read_data_high,
            false,
        );
        machine.memory_bus.cia_a.set_icr(0x90);
        machine.memory_bus.cia_b.set_icr(0x90);
        machine.step_cycles(6);
        assert_eq!(machine.memory_bus.cia_a.icr() & 0x90, 0);
        assert_eq!(machine.memory_bus.cia_b.icr() & 0x90, 0x90);
        machine.step_cycles(3);
        assert_eq!(
            machine.memory_bus.cia_b.icr_debug() & 0x10,
            0,
            "held INDEX is one edge"
        );
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            machine.floppy.pins.read_data_high,
            true,
        );
        machine.step_cycles(2);
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            machine.floppy.pins.read_data_high,
            false,
        );
        machine.step_cycles(2);
        assert_eq!(machine.memory_bus.cia_b.icr_debug() & 0x10, 0x10);
        assert_eq!(machine.memory_bus.cia_a.icr_debug() & 0x10, 0);
    }
}

#[test]
fn granted_audio_and_sprite_bus_words_use_receiver_queues_once() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        // Deterministic granted RGA/data outputs, not reconstructed DMA scheduling.
        for channel in 0..4 {
            for word in [0x1234, 0x6789] {
                let reg = custom_reg::paula::REGISTER_AUD0DAT + channel as u16 * 16;
                machine.memory_bus.agnus.pending_dma_write = Some((reg, word));
                let before = machine.memory_bus.paula.audio.channels[channel].dat;
                machine.step_cck();
                assert!(machine.memory_bus.agnus.pending_dma_write.is_none());
                assert_eq!(machine.memory_bus.paula.audio.channels[channel].dat, before);
                machine.step_cck();
                assert_eq!(machine.memory_bus.paula.audio.channels[channel].dat, word);
                assert!(machine.memory_bus.paula.mutations.is_empty());
            }
        }
        for sprite in 0..8 {
            for (offset, value) in [(4, 0x1357), (6, 0x2468)] {
                let reg = custom_reg::denise::REGISTER_SPR0POS + sprite as u16 * 8 + offset;
                machine.memory_bus.agnus.pending_dma_write = Some((reg, value));
                machine.step_cck();
                machine.step_cck();
                let channel = &machine.memory_bus.denise.sprites.channels()[sprite];
                assert_eq!(
                    if offset == 4 {
                        channel.data_a
                    } else {
                        channel.data_b
                    },
                    value
                );
            }
        }
    }
}

#[test]
fn dma_overflow_stops_before_later_cck_work_and_retains_the_rejected_output() {
    let mut machine = idle(VideoStandard::Pal);
    for _ in 0..machine_loop::paula::Paula::MUTATION_CAPACITY {
        assert!(machine.memory_bus.paula.set_auddat(0, 0x1111));
    }
    // Keep the receiving local queue busy across the common issue boundary.
    let pending = machine.memory_bus.paula.mutations.pending().to_vec();
    machine.memory_bus.paula.mutations.clear();
    for mutation in pending {
        assert!(machine.memory_bus.paula.mutations.stage(
            mutation.reg_offset,
            mutation.value,
            5,
            mutation.mode,
        ));
    }
    let output = Some((custom_reg::paula::REGISTER_AUD1DAT, 0x4567));
    machine.memory_bus.agnus.pending_dma_write = output;
    let cia_phase = machine.memory_bus.cia_a.eclock_phase;
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        machine.step_cck();
    }))
    .unwrap_err();
    let message = error.downcast_ref::<String>().unwrap();
    assert!(message.contains("Mutation queue overflow"), "{message}");
    assert!(!message.contains("queue="), "{message}");
    assert!(!message.contains("producer="), "{message}");
    assert!(message.contains("capacity=32, occupancy=32,"), "{message}");
    assert!(
        message.contains("register=$00BA, value=$4567,"),
        "{message}"
    );
    assert!(
        message.contains("delay=1, mode=Pipeline, site="),
        "{message}"
    );
    let site = message.split_once("site=").unwrap().1;
    let (path, position) = site.rsplit_once(".rs:").unwrap();
    let (line, column) = position.split_once(':').unwrap();
    assert!(!path.is_empty(), "{message}");
    assert!(line.parse::<std::num::NonZeroU32>().is_ok(), "{message}");
    assert!(column.parse::<std::num::NonZeroU32>().is_ok(), "{message}");
    assert_eq!(machine.memory_bus.agnus.pending_dma_write, output);
    assert_eq!(machine.memory_bus.paula.audio.channels[1].dat, 0);
    assert_eq!(machine.memory_bus.cia_a.eclock_phase, cia_phase);
    assert_eq!(machine.cck, 1);
}

#[test]
fn valid_pending_dma_output_continues_identically_after_a_snapshot() {
    let mut machine = idle(VideoStandard::Pal);
    machine.memory_bus.agnus.pending_dma_write =
        Some((custom_reg::paula::REGISTER_AUD1DAT, 0x4567));
    let state =
        serde_json::from_str::<A500State>(&serde_json::to_string(&machine.save_state()).unwrap())
            .unwrap();
    let mut restored = idle(VideoStandard::Pal);
    restored.load_state(&state);
    for _ in 0..6 {
        machine.step_cck();
        restored.step_cck();
        assert!(machine.save_state() == restored.save_state());
    }
    assert!(machine.memory_bus.agnus.pending_dma_write.is_none());
    assert_eq!(machine.memory_bus.paula.audio.channels[1].dat, 0x4567);
}

#[test]
fn rga_events_arrive_at_receiver_phase_without_copying_agnus_counters() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        machine.memory_bus.agnus.vpos = 100;
        machine.memory_bus.denise.sync.vpos = 7;
        machine.memory_bus.denise.sync.hpos = 40;
        machine.memory_bus.denise.sync.synchronized = true;
        machine.memory_bus.paula.sync.cck_since_horizontal = 20;
        machine.step_cck(); // Source HPOS 1: first refresh strobe.
        assert_eq!(
            machine.memory_bus.agnus.pins.rga_strobe,
            Some(custom_reg::denise::REGISTER_STRHOR)
        );
        assert_eq!(machine.memory_bus.denise.sync.vpos, 7);
        assert_eq!(machine.memory_bus.denise.sync.hpos, 41);
        machine.step_cck(); // Retained address reaches both documented recipients.
        assert_eq!(machine.memory_bus.denise.sync.vpos, 8);
        assert_eq!(machine.memory_bus.denise.sync.hpos, 1);
        assert_eq!(machine.memory_bus.paula.sync.cck_since_horizontal, 0);
        assert_ne!(
            machine.memory_bus.denise.sync.vpos,
            machine.memory_bus.agnus.vpos
        );
        machine.step_cck();
        assert_eq!(
            machine.memory_bus.denise.sync.vpos, 8,
            "one event must not repeat"
        );
        assert_eq!(machine.memory_bus.paula.sync.cck_since_horizontal, 1);
    }
}

#[test]
fn reset_cancels_pending_connector_and_bus_deliveries() {
    let mut machine = idle(VideoStandard::Pal);
    machine.keyboard.pins.reset_line_asserted = true;
    machine.keyboard.pins.clock_high = false;
    machine.floppy.publish_disk_signals(
        floppy::DiskSignalSource::ExternalConnector,
        machine.floppy.pins.read_data_high,
        false,
    );
    machine.step_cck();
    assert!(machine.keyboard_reset_asserted);
    machine.memory_bus.agnus.pending_dma_write =
        Some((custom_reg::paula::REGISTER_AUD0DAT, 0xffff));
    machine.reset_warm();
    assert!(!machine.keyboard_reset_asserted);
    machine.cpu.state.set_stopped(true);
    machine.step_cycles(2);
    assert_eq!(
        machine.cck, 2,
        "warm reset cancels the pending keyboard reset"
    );
    assert!(machine.memory_bus.cia_a.pins.flag_high);
    assert!(machine.memory_bus.cia_b.pins.flag_high);
    assert!(machine.memory_bus.cia_a.pins.cnt_input_high);
    assert!(machine.memory_bus.agnus.pending_dma_write.is_none());
    assert_eq!(machine.memory_bus.paula.audio.channels[0].dat, 0);
    assert_eq!(machine.memory_bus.cia_a.icr_debug(), 0);
    assert_eq!(machine.memory_bus.cia_b.icr_debug(), 0);
}

#[test]
fn disk_data_gate_and_controller_output_direction_reach_connector_inputs() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut machine = idle(standard);
        machine.floppy.publish_disk_signals(
            floppy::DiskSignalSource::ExternalConnector,
            false,
            machine.floppy.pins.index_high,
        );
        machine.memory_bus.paula.pins.disk_write_high = false;
        machine.memory_bus.paula.pins.disk_write_enable = true;
        assert!(machine.memory_bus.cia_a.set_ddra(0xc0));
        assert!(machine.memory_bus.cia_a.set_pra(0x40));
        assert!(machine.memory_bus.paula.set_potgo(0x0f00));
        machine.step_cck();
        assert!(machine.memory_bus.paula.pins.disk_read_high);
        assert!(machine.floppy.pins.write_data_high);
        assert!(machine.floppy.pins.write_enable_high);
        assert_eq!(machine.game_ports.pins.pot_output_mask, 0);
        machine.step_cck();
        assert!(!machine.memory_bus.paula.pins.disk_read_high);
        assert!(!machine.floppy.pins.write_data_high);
        assert!(!machine.floppy.pins.write_enable_high);
        // One CCK to commit POTGO, then one captured connector delivery.
        assert_eq!(machine.game_ports.pins.pot_output_mask, 0x0500);
        assert_eq!(machine.game_ports.pins.fire_output_mask, 0);
        machine.step_cck();
        assert_eq!(machine.game_ports.pins.pot_output_mask, 0x0500);
        assert_eq!(machine.game_ports.pins.pot_output_high, 0x0500);
        assert_eq!(machine.game_ports.pins.fire_output_mask, 0xc0);
        assert_eq!(machine.game_ports.pins.fire_output_high, 0x40);
        assert!(!machine.floppy.drive(0).disk_inserted);
        assert_eq!(machine.memory_bus.paula.disk.buffered_words(), 0);
        machine.memory_bus.paula.pins.disk_write_enable = false;
        machine.step_cycles(2);
        assert!(machine.floppy.pins.write_enable_high);
    }
}
