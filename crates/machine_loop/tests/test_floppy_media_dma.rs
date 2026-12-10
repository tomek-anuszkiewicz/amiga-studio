//! Prepared magnetic transitions through Paula, DMAL, Agnus and Chip RAM.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "floppy_media_dma/connector_delivery.rs"]
mod connector_delivery;
#[path = "floppy_media_dma/fixture.rs"]
mod fixture;
#[path = "floppy_media_dma/patterns.rs"]
mod patterns;
#[path = "floppy_media_dma/track_transfers.rs"]
mod track_transfers;
use config::VideoStandard;
use fixture::*;
use machine_loop::{A500Machine, A500State};

#[test]
fn repeated_headless_slices_stop_before_appending_a_gate_beyond_capacity() {
    let mut machine = mounted(VideoStandard::Pal, 0, common::nominal_disk());
    machine.floppy.enable_floppy_recording_observer();
    machine.run();
    let initial = machine.floppy.recording_storage().unwrap();
    // Alternate the captured SIDE wire with the write gate held active. Each
    // slice after the first closes one nonempty gate on the physical drive.
    let clock = |machine: &mut A500Machine, n: usize| {
        machine.floppy.capture_inputs(floppy::FloppyInputs {
            control: if n % 2 == 0 { 0x77 } else { 0x73 },
            write_enable_high: false,
            write_data_high: true,
        });
        machine.run_slice(1);
    };
    for n in 0..=initial.gate_capacity {
        clock(&mut machine, n);
    }
    let full = machine.floppy.recording_storage().unwrap();
    assert_eq!(full.gates, initial.gate_capacity);
    assert_eq!(full.sample_bytes, full.gates);
    assert!(full.sample_bytes < full.sample_capacity);
    let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        clock(&mut machine, initial.gate_capacity + 1);
    }));
    let error = error.expect_err("the next headless slice must report recording queue overflow");
    assert!(error
        .downcast_ref::<String>()
        .unwrap()
        .contains("Floppy recording queue overflow"));
    assert_eq!(machine.floppy.recording_storage(), Some(full));
}

#[test]
fn final_header_word_depends_on_pending_disk_words() {
    let ready = mounted(VideoStandard::Pal, 1, common::nominal_disk());
    for (phase, pending, expected_pointer) in [(0, 1, 0x2008), (140, 0, 0x2006)] {
        let mut m = ready.clone();
        m.agnus.hpos = phase;
        for address in (0x2000..=0x2008).step_by(2) {
            m.physical_memory.write_chip_word_debug(address, 0xdead);
        }
        start_dma(&mut m, 0x2000, 0x8004, 0x4489);
        // The final header byte changes from $55 to $29 regardless of DMA admission.
        let mut saw_final_byte = false;
        let mut completions = 0;
        for _ in 0..1_200 {
            let prior_byte = m.paula.peek_dskbytr() as u8;
            let prior_words = m.paula.disk.buffered_words();
            let prior_pointer = m.agnus.dskpt;
            let block_set = m.paula.intreqr() & 2 != 0;
            m.step_cck();
            if prior_byte == 0x55 && m.paula.peek_dskbytr() as u8 == 0x29 {
                assert!(!saw_final_byte);
                saw_final_byte = true;
                assert_eq!(prior_words, pending);
                assert_eq!(prior_pointer, 0x2006 - 2 * pending as u32);
                assert_eq!(m.agnus.dskpt, prior_pointer, "no concurrent RAM grant");
                assert_eq!(
                    m.paula.disk.buffered_words(),
                    if pending == 0 { 0 } else { 2 }
                );
                assert_eq!(m.paula.intreqr() & 2 != 0, pending == 0);
            }
            if !block_set && m.paula.intreqr() & 2 != 0 {
                completions += 1;
                assert!(saw_final_byte);
                assert_eq!(m.agnus.dskpt, expected_pointer);
                assert!(m.paula.set_intreq(2));
            }
        }
        assert!(saw_final_byte);
        assert_eq!(completions, 1);
        assert!(!m.paula.dma_active);
        assert_eq!(m.agnus.dskpt, expected_pointer);
        assert_eq!(m.paula.intreqr() & 2, 0);
        let words = [0x2000, 0x2002, 0x2004, 0x2006, 0x2008]
            .map(|address| m.physical_memory.read_chip_word_debug(address));
        let final_word = if pending == 0 { 0xdead } else { 0x5529 };
        assert_eq!(words, [0x4489, 0x552a, 0xaaa5, final_word, 0xdead]);
    }
}

#[test]
fn chip_ram_write_pulses_survive_serialization_and_read_back_at_their_recorded_spacing() {
    let words = [
        0xaaaa, 0x5224, 0x9254, 0xaa49, 0x24a9, 0x2a52, 0x492a, 0x9292,
    ];
    let mut machine = mounted(VideoStandard::Pal, 0, common::nominal_disk());
    for (i, word) in words.into_iter().enumerate() {
        machine
            .physical_memory
            .write_chip_word_debug(0x2000 + 2 * i as u32, word);
    }
    start_dma(&mut machine, 0x2000, 0xc008, 0x5224);
    for _ in 0..1000 {
        machine.step_cck();
        if machine.paula.pins.disk_write_enable {
            break;
        }
    }
    assert!(machine.paula.pins.disk_write_enable && machine.floppy.pins.write_enable_high);
    let json = serde_json::to_string(&machine.save_state()).unwrap();
    let mut restored = A500Machine::new(config::A500Config::default());
    restored.load_state(&serde_json::from_str(&json).unwrap());
    let mut gate_open_ticks = 0;
    for _ in 0..2000 {
        machine.step_cck();
        restored.step_cck();
        assert_eq!(machine.floppy.pins, restored.floppy.pins);
        assert_eq!(machine.agnus.dskpt, restored.agnus.dskpt);
        assert_eq!(machine.paula.dma_active, restored.paula.dma_active);
        gate_open_ticks += usize::from(!machine.floppy.pins.write_enable_high);
    }
    assert_eq!(gate_open_ticks, words.len() * 16 * 7);
    assert_eq!(machine.agnus.dskpt, 0x2010);
    assert_eq!(machine.paula.dsklen & 0x3fff, 0);
    assert_eq!(machine.paula.interrupts.intreq & 2, 2);
    assert_eq!(machine.save_state(), restored.save_state());
    assert!(restored.paula.set_intreq(0x1002));
    restored.step_cycles(3);
    assert_eq!(restored.paula.interrupts.intreq & 0x1002, 0);
    // Start at sector zero again. Only the guest write contains the C2 sync.
    align_to_index(&mut restored, VideoStandard::Pal);
    restored
        .physical_memory
        .write_chip_word_debug(0x400c, 0xdead);
    assert_eq!(restored.paula.interrupts.intreq & 2, 0);
    start_dma(&mut restored, 0x4000, 0x8006, 0x5224);
    let returned: Vec<_> = complete(&mut restored)
        .into_iter()
        .map(|(_, word)| word)
        .collect();
    assert_eq!(returned, words[2..]);
    assert_eq!(restored.agnus.dskpt, 0x400c);
    assert_eq!(
        restored.physical_memory.read_chip_word_debug(0x400c),
        0xdead
    );
    assert_eq!(restored.paula.dsklen & 0x3fff, 0);
    assert_eq!(restored.paula.interrupts.intreq & 0x1002, 0x1002);
}

#[test]
fn reset_cancels_active_dma_but_preserves_media_without_false_completion() {
    let mut m = mounted(VideoStandard::Pal, 0, common::nominal_disk());
    m.agnus.hpos = 120;
    start_dma(&mut m, 0x2000, 0x8000 | 24, 0x4489);
    while m.agnus.dskpt < 0x2006 {
        m.step_cck();
    }
    m.floppy.capture_inputs(floppy::FloppyInputs {
        control: 0x74,
        write_data_high: false,
        write_enable_high: false,
    });
    let mut cold = m.clone();
    cold.reset();
    m.reset_warm();
    for machine in [&mut cold, &mut m] {
        machine.cpu.state.set_stopped(true);
        assert!(machine.floppy.drive(0).disk_inserted);
        assert!(!machine.floppy.drive(0).motor_on);
        machine.step_cycles(1000);
        assert_eq!(machine.agnus.dskpt, 0);
        assert!(!machine.paula.dma_active);
        assert_eq!(machine.paula.disk.buffered_words(), 0);
        assert_eq!(machine.paula.interrupts.intreq & 0x1002, 0);
        assert!(machine.floppy.pins.write_enable_high && machine.floppy.pins.index_high);
    }
    assert_eq!(cold.floppy, m.floppy);
}

#[test]
fn cia_step_during_a_read_silences_pulses_until_the_new_cylinder_settles() {
    const TRACK_BITS: u64 = 100_000;
    const TRACK_BYTES: usize = TRACK_BITS as usize / 8;
    const HEAD_ARRIVAL: u64 = 10_641;
    const READ_ELIGIBLE: u64 = HEAD_ARRIVAL + 53_204;
    const CLEAR_SYNC: u64 = 16 * 8 + 1;
    const SYNC_REQUEST: u16 = 0x1000;
    const CIAB_PRB: u32 = config::cia_reg::cia_b::REGISTER_PRB;

    // The unselected side of cylinder 0 and later surfaces are silent.
    let blank = floppy::Track::from_nominal_cells(&[0; TRACK_BYTES]).unwrap();
    let mut tracks = vec![blank; 160];
    for (surface, byte) in [(0, 0xff), (2, 0x88)] {
        tracks[surface] =
            floppy::Track::from_packed_revolution(100_000, vec![byte; TRACK_BYTES]).unwrap();
    }
    let disk = floppy::FloppyDisk::from_tracks(tracks).unwrap();
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, disk);
    assert!(!m.floppy.pins.index_high);
    let index_cck = m.cck;
    let turn_cck = u64::from(standard.color_clock_hz() / 5);
    let boundary = |bit: u64| ((bit + 1) * turn_cck).div_ceil(TRACK_BITS);
    assert!(m.paula.set_adkcon(0x8100));
    assert!(m.paula.set_dsksync(0x0001));

    m.step_cycles(boundary(0));
    assert!(!m.floppy.pins.read_data_high);
    assert!(m.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.floppy.pins.read_data_high);
    assert!(!m.paula.pins.disk_read_high);
    m.step_cck();
    assert!(m.paula.pins.disk_read_high);
    m.step_cycles(index_cck + boundary(17) + 4 - m.cck);
    assert_eq!(m.paula.read_dskbytr() & 0x80ff, 0x80ff);
    assert_eq!(m.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);

    common::cia::write_byte(&mut m, CIAB_PRB, 0x75); // Set the direction inward.
    m.step_cycles(10);
    common::cia::write_byte(&mut m, CIAB_PRB, 0x74);
    m.step_cycles(10);

    // At this E-clock phase, releasing STEP reaches the drive six CCKs later.
    // Delay by whole E-clock periods so the first eligible CCK has a $88 pulse.
    let earliest_read = m.cck - index_cck + 6 + READ_ELIGIBLE - 1;
    let first_bit = (0..TRACK_BITS)
        .step_by(4) // $88 records a transition on bits 0 and 4 of every byte.
        .find(|&bit| {
            let angle = boundary(bit);
            angle >= earliest_read && (angle - earliest_read) % 5 == 0
        })
        .expect("seek stays within the starting revolution");
    let first_pulse = boundary(first_bit);
    let second_pulse = boundary(first_bit + 4);
    m.step_cycles(first_pulse - earliest_read);
    common::cia::write_byte(&mut m, CIAB_PRB, 0x75);
    assert_eq!(m.floppy.pins.control_input, 0x74);
    assert!(m.floppy.drive(0).is_disk_changed());
    let last_old_pin_high = m.floppy.pins.read_data_high;

    // The delivered rising STEP counts as tick one. Rotation continues from INDEX.
    let step_angle = m.cck + 1 - index_cck;
    assert_eq!(first_pulse, step_angle + READ_ELIGIBLE - 1);

    for angle in step_angle..=second_pulse + 4 {
        let tick = angle - step_angle + 1;
        m.step_cck();
        assert_eq!(m.floppy.pins.control_input, 0x75, "travel tick {tick}");
        assert!(!m.floppy.drive(0).is_disk_changed(), "travel tick {tick}");
        assert_eq!(
            m.floppy.drive(0).cylinder,
            u8::from(tick >= HEAD_ARRIVAL),
            "travel tick {tick}"
        );
        assert_eq!(
            m.cia_a.pins.port_a_input & 0x20,
            0,
            "READY at travel tick {tick}"
        );

        assert_eq!(
            m.floppy.pins.read_data_high,
            angle != first_pulse && angle != second_pulse,
            "drive at travel tick {tick}"
        );
        let paula_pin_high = if tick == 1 {
            last_old_pin_high
        } else {
            angle != first_pulse + 1 && angle != second_pulse + 1
        };
        assert_eq!(
            m.paula.pins.disk_read_high, paula_pin_high,
            "Paula at travel tick {tick}"
        );
        assert_eq!(
            m.paula.peek_dskbytr() & 0x1000 != 0,
            (first_pulse + 4..first_pulse + 11).contains(&angle),
            "WORDEQUAL at travel tick {tick}"
        );
        if tick == CLEAR_SYNC {
            assert_eq!(m.paula.peek_dskbytr() & 0x80ff, 0x8000);
            assert_eq!(m.paula.intreqr() & SYNC_REQUEST, SYNC_REQUEST);
            assert!(m.paula.set_intreq(SYNC_REQUEST));
        }
        if tick > CLEAR_SYNC {
            assert_eq!(
                m.paula.intreqr() & SYNC_REQUEST != 0,
                angle >= first_pulse + 4,
                "DSKSYN at travel tick {tick}"
            );
        }
    }
    assert!(!m.paula.dma_active);
}

#[test]
fn drive_index_latches_only_one_ciab_flag_request_per_revolution() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, common::nominal_disk());
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(3);
    assert_eq!(m.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.cia_a.icr() & 0x10, 0);
    let width = (standard.color_clock_hz() * 4).div_ceil(1000);
    m.step_cycles(u64::from(width - 4));
    assert!(!m.floppy.pins.index_high);
    m.step_cycles(2);
    assert!(m.floppy.pins.index_high);
    assert!(m.cia_b.pins.flag_high);
    assert_eq!(m.cia_b.icr() & 0x10, 0);
    m.step_cycles(u64::from(standard.color_clock_hz() / 5 - width - 1));
    assert!(!m.floppy.pins.index_high);
    assert!(m.cia_b.pins.flag_high);
    m.step_cck();
    assert_eq!(m.cia_b.icr() & 0x10, 0x10);
    assert_eq!(m.cia_a.icr() & 0x10, 0);
}

fn compare_snapshot(m: &mut A500Machine, ticks: u32) {
    let encoded = serde_json::to_string(&m.save_state()).unwrap();
    let mut resumed = A500Machine::new(config::A500Config::default());
    resumed.load_state(&serde_json::from_str(&encoded).unwrap());
    for _ in 0..ticks {
        m.step_cck();
        resumed.step_cck();
        assert_eq!(m.floppy.pins, resumed.floppy.pins);
        assert_eq!(m.cia_a.pins.port_a_input, resumed.cia_a.pins.port_a_input);
        assert_eq!(m.floppy.drive(0).cylinder, resumed.floppy.drive(0).cylinder);
    }
    assert_eq!(m.save_state(), resumed.save_state());
}

#[test]
fn snapshots_preserve_transient_motion_head_activity_and_the_asserted_index() {
    let standard = VideoStandard::Pal;
    let mut m = mounted(standard, 0, common::nominal_disk());
    compare_snapshot(&mut m, 14_200); // Resume inside the INDEX aperture.
    common::cia::write_byte(&mut m, 0xbfd100, 0xff);
    common::cia::write_byte(&mut m, 0xbfd100, 0xf7);
    m.step_cycles(3721);
    compare_snapshot(&mut m, 2000); // Coasting with flux still passing the head.
    common::cia::write_byte(&mut m, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut m, 0xbfd100, 0x75);
    m.step_cycles(1700);
    assert!(!m.floppy.drive(0).is_ready());
    compare_snapshot(&mut m, 42_000);
    assert!(m.floppy.drive(0).is_ready());
    common::cia::write_byte(&mut m, 0xbfd100, 0x74);
    m.step_cycles(10);
    common::cia::write_byte(&mut m, 0xbfd100, 0x75);
    m.step_cycles(397);
    compare_snapshot(&mut m, 10_641);
    assert_eq!(m.floppy.drive(0).cylinder, 1);
    compare_snapshot(&mut m, 53_204);
}

#[test]
fn cold_warm_and_guest_reset_cancel_seek_and_dma_and_retain_the_recording_and_angle() {
    let mut reference = common::continuation::rom_machine(&[0x4e70, 0x60fe]);
    reference.cpu.state.set_stopped(true);
    reference
        .floppy
        .drive_mut(0)
        .insert_disk(common::nominal_disk());
    reference.floppy.drive_mut(0).cylinder = 23;
    common::cia::configure_drive_control_outputs(&mut reference);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x75);
    reference.step_cycles(9_567);
    for addr in (0x2000..0x2100).step_by(2) {
        reference
            .physical_memory
            .write_chip_word_debug(addr, 0xaaaa);
    }
    start_dma(&mut reference, 0x2000, 0xc080, 0x4489);
    reference.step_cycles(1_000);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x74);
    reference.step_cycles(10);
    common::cia::write_byte(&mut reference, 0xbfd100, 0x75);
    reference.floppy.drive_mut(0).write_protected = true;

    // The drive advances before the CPU in each CCK. Keep the reference
    // running up to the same physical instant at which the guest asserts RESET.
    let mut guest = reference.clone();
    guest.cpu.state.set_stopped(false);
    for _ in 0..66 {
        reference.step_cck();
        guest.step_cck();
        if guest.cpu.state.is_reset_line_asserted() {
            break;
        }
    }
    assert!(guest.cpu.state.is_reset_line_asserted());
    assert!(reference.paula.dma_active && reference.agnus.dskpt > 0x2000);
    assert!(!reference.floppy.pins.write_enable_high);
    assert!(reference
        .floppy
        .pins
        .incoming
        .is_some_and(|input| !input.write_enable_high));

    let before = serde_json::to_value(&reference.floppy.drive(0)).unwrap();
    assert_ne!(before["spindle_speed"], 0);
    assert_eq!(before["head_travel"][0], 24);
    assert_eq!(before["cylinder"], 23);
    assert_eq!(before["disk_change_flip_flop"], false);
    assert_ne!(before["spindle_fraction"], 0);
    assert_ne!(before["cell_phase"], 0);
    assert!(before["track_data"][46]["Recorded"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block.get("Recorded").is_some()));
    let mut cold = reference.clone();
    cold.reset();
    cold.cpu.state.set_stopped(true);
    reference.reset_warm();
    reference.cpu.state.set_stopped(true);
    for machine in [&mut cold, &mut reference, &mut guest] {
        let released = floppy::FloppyPins {
            incoming: Some(floppy::FloppyInputs {
                control: 0xff,
                write_data_high: true,
                write_enable_high: true,
            }),
            ..Default::default()
        };
        assert_eq!(machine.floppy.pins, released);
        for _ in 0..12_000 {
            machine.step_cck();
            assert_eq!(machine.floppy.pins, released);
            assert!(!machine.paula.dma_active);
            assert_eq!(machine.agnus.dskpt, 0);
            assert_eq!(machine.paula.interrupts.intreq & 0x1002, 0);
        }
        assert_eq!(machine.paula.disk.buffered_words(), 0);
        let drive = &machine.floppy.drive(0);
        assert!(drive.connected && drive.disk_inserted && drive.write_protected);
        assert!(!drive.motor_on && !drive.selected && !drive.is_ready());
        let after = serde_json::to_value(drive).unwrap();
        assert!(
            before["track_data"] == after["track_data"],
            "reset changed the recorded medium"
        );
        for field in [
            "cylinder",
            "disk_change_flip_flop",
            "rotation_bit",
            "cell_phase",
            "spindle_fraction",
        ] {
            assert_eq!(before[field], after[field], "{field}");
        }
        assert_eq!(after["spindle_speed"], 0);
        assert!(after["head_travel"].is_null());
        assert_eq!(after["settle_cck"], 0);
        assert_eq!(after["read_recovery_cck"], 0);
    }
    assert_eq!(
        guest.cpu.state.instruction_pc(),
        common::continuation::BOOT_PC + 2
    );
}

#[test]
fn resetting_mid_seek_preserves_the_recording_and_fractional_angle_and_cancels_pending_work() {
    let mut controller = floppy::ScheduledFloppy::default();
    controller.drive_mut(0).insert_disk(common::nominal_disk());
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x7f,
        write_data_high: true,
        write_enable_high: true,
    });
    controller.step_cck();
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x75,
        write_data_high: false,
        write_enable_high: false,
    });
    for _ in 0..9_567 {
        controller.step_cck();
    }
    for control in [0x74, 0x75] {
        controller.capture_inputs(floppy::FloppyInputs {
            control,
            write_data_high: false,
            write_enable_high: false,
        });
        controller.step_cck();
    }
    controller.capture_inputs(floppy::FloppyInputs {
        control: 0x74,
        write_data_high: false,
        write_enable_high: false,
    });
    controller.drive_mut(0).write_protected = true;
    // Read the saved representation to observe fractional angle and recorded
    // media without adding debugger accessors to the drive's execution path.
    let before = serde_json::to_value(&controller.drive(0)).unwrap();
    assert!(before["head_travel"].is_array());
    assert_ne!(before["spindle_fraction"], 0);
    assert_ne!(before["cell_phase"], 0);
    assert!(before["track_data"][0]["Recorded"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block.get("Recorded").is_some()));
    controller.reset();
    for _ in 0..12_000 {
        controller.sample_input_pins();
        controller.step_cck();
    }
    let drive = &controller.drive(0);
    let after = serde_json::to_value(drive).unwrap();
    assert!(drive.connected && drive.disk_inserted && drive.write_protected);
    for field in [
        "track_data",
        "cylinder",
        "disk_change_flip_flop",
        "spindle_fraction",
        "cell_phase",
        "rotation_bit",
    ] {
        assert_eq!(before[field], after[field], "{field}");
    }
    assert!(!drive.motor_on && !drive.selected && !drive.is_ready());
    assert_eq!(after["spindle_speed"], 0);
    assert!(after["head_travel"].is_null());
    assert_eq!(after["settle_cck"], 0);
    assert_eq!(after["read_recovery_cck"], 0);
    assert_eq!(controller.pins, floppy::FloppyPins::default());
}

#[test]
fn full_snapshots_keep_all_track_wire_tags_and_resume_the_exact_pulses_and_dma() {
    let standard = VideoStandard::Pal;
    let hz = standard.color_clock_hz();
    let bytes = include_bytes!("../../floppy/tests/fixtures/zero_sector_surface_0.bin");
    for tag in ["Encoded", "Recorded", "ExtendedNominal", "ExtendedRaw"] {
        let track = match tag {
            "ExtendedNominal" => floppy::Track::from_packed_revolution(100_000, bytes.to_vec()),
            "ExtendedRaw" => {
                let mut packed = bytes.to_vec();
                packed.push(0xb3); // Six data bits and two low padding bits.
                floppy::Track::from_packed_revolution(100_006, packed)
            }
            _ => floppy::Track::from_nominal_cells(bytes),
        }
        .unwrap();
        let silent = floppy::Track::from_nominal_cells(&[0; 12_500]).unwrap();
        let mut tracks = vec![silent; 160];
        tracks[0] = track;
        let mut original = mounted(
            standard,
            0,
            floppy::FloppyDisk::from_tracks(tracks).unwrap(),
        );
        if matches!(tag, "Recorded" | "ExtendedRaw") {
            assert!(!original.floppy.pins.index_high);
            assert!(!original.floppy.tracks(0).as_ref().unwrap()[0].pulse_at(2, hz));
            // Advance from INDEX with the motherboard parked. Deliver the
            // connector capture before stepping each drive clock.
            original.floppy.step_cck();
            for gate_open in [true, false] {
                original.floppy.capture_inputs(floppy::FloppyInputs {
                    control: 0x77,
                    write_enable_high: !gate_open,
                    write_data_high: !gate_open,
                });
                original.floppy.step_cck();
                assert_eq!(original.floppy.pins.write_enable_high, !gate_open);
            }
            original.floppy.rebase_cck(original.cck);
            // The new transition is at tick 2, before the first nominal cell boundary.
            assert!(original.floppy.tracks(0).as_ref().unwrap()[0].pulse_at(2, hz));
            align_to_index(&mut original, standard);
        }

        let wire = serde_json::to_value(&original.floppy.tracks(0).as_ref().unwrap()[0]).unwrap();
        let contents = &wire[tag];
        match tag {
            "ExtendedRaw" => {
                assert_eq!(contents["bits"], 100_006);
                assert_eq!(contents["data"][0], 0xaa);
                assert_eq!(contents["data"][12_500], 0xb3);
                assert_eq!(contents["overrides"][0], 32);
            }
            "Recorded" => assert_eq!(contents[0]["Recorded"][0][0], 1 | (1 << 2)),
            _ => assert_eq!(contents[0]["Encoded"][0], 0xaa),
        }

        original.agnus.hpos = 120;
        start_dma(&mut original, 0x2000, 0x8000 | 13, 0x4489);
        for _ in 0..1_200 {
            original.step_cck();
            if original.agnus.dskpt == 0x2006 {
                break;
            }
        }
        assert_eq!(original.agnus.dskpt, 0x2006, "{tag}");
        assert!(original.paula.dma_active);
        let mut receiving = A500Machine::new(config::A500Config::default());
        let serialized = serde_json::to_vec(&original.save_state()).unwrap();
        receiving.load_owned_state(serde_json::from_slice(&serialized).unwrap());
        assert_eq!(original.save_state(), receiving.save_state());

        let transfers = complete(&mut original);
        assert_eq!(transfers.len(), 10);
        assert_eq!(transfers, complete(&mut receiving));
        assert_eq!(original.save_state(), receiving.save_state());
        let mut seen_index = false;
        for _ in 0..=hz / 5 {
            let released = original.floppy.pins.index_high;
            original.floppy.step_cck();
            receiving.floppy.step_cck();
            assert_eq!(original.floppy.pins, receiving.floppy.pins);
            if released && !original.floppy.pins.index_high {
                seen_index = true;
                break;
            }
        }
        assert!(seen_index, "{tag}");
    }
}
