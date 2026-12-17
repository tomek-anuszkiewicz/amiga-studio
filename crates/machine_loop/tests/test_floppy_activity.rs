//! Only physical drive events contribute to the player indicator.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::MachineHarness;
use config::custom_reg;

#[test]
fn live_and_debug_reads_preserve_physical_drive_activity() {
    let mut harness = MachineHarness::new();
    let m = &mut harness.machine;
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, 0x77);
    m.step_cycles(2);
    assert!(m.floppy.drive(0).selected && m.floppy.drive(0).motor_on);
    m.memory_bus.paula.dskbytr = 0x805a;
    for _ in 0..2 {
        assert_eq!(
            m.memory_bus
                .read_custom_word_debug(custom_reg::paula::REGISTER_DSKBYTR)
                & 0x80ff,
            0x805a
        );
    }
    assert_eq!(
        m.memory_bus
            .read_custom_word(custom_reg::paula::REGISTER_DSKBYTR)
            & 0x80ff,
        0x805a
    );
    assert_eq!(
        m.memory_bus
            .read_custom_word(custom_reg::paula::REGISTER_DSKBYTR)
            & 0x80ff,
        0x005a
    );
    assert_eq!(m.floppy.take_activity(), [false; 4]);
}

#[test]
fn cpu_byte_consumption_acknowledges_the_byte_without_a_drive_event() {
    let mut harness = MachineHarness::new();
    let m = &mut harness.machine;
    m.floppy.drive_mut(0).insert_disk(common::nominal_disk());
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, 0x77);
    m.step_cycles(3);
    harness.load_cpu_code(0x1000, &[0x3039, 0x00df, 0xf01a, 0x60fe]); // MOVE.W DSKBYTR,D0
    let m = &mut harness.machine;
    // Present one byte without changing the live CPU/bus consumption path.
    m.memory_bus.paula.dskbytr = 0x8001;
    for _ in 0..100 {
        m.step_cck();
        if m.memory_bus.paula.dskbytr & 0x8000 == 0 {
            assert_eq!(m.floppy.take_activity(), [false; 4]);
            return;
        }
    }
    panic!("CPU did not read the disk byte");
}

#[test]
fn serialized_words_with_no_medium_leave_drives_idle() {
    let mut harness = MachineHarness::new();
    let m = &mut harness.machine;
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0x7f);
    common::cia::write_byte(m, 0xbfd100, 0x77);
    m.step_cycles(3);
    assert!(m
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DSKPTL, 0x2000));
    assert!(m
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_DMACON, 0x8210));
    assert!(m.memory_bus.paula.set_dsklen(0xc002));
    m.step_cycles(3);
    assert!(m.memory_bus.paula.set_dsklen(0xc002));
    m.step_cycles(3000);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    assert!(!m.memory_bus.paula.pins.disk_write_enable);
    m.step_cycles(1000);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
}

#[test]
fn empty_drive_reports_only_accepted_head_travel() {
    let mut harness = MachineHarness::new();
    let m = &mut harness.machine;
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0xf5);
    m.step_cycles(2);
    common::cia::write_byte(m, 0xbfd100, 0xf4);
    m.step_cycles(10);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    common::cia::write_byte(m, 0xbfd100, 0xf5);
    m.step_cycles(63_847);
    assert_eq!(m.floppy.take_activity(), [true, false, false, false]);
    assert_eq!(m.floppy.drive(0).cylinder, 1);
    common::cia::write_byte(m, 0xbfd100, 0xf7);
    m.step_cycles(10);
    common::cia::write_byte(m, 0xbfd100, 0xf6);
    m.step_cycles(10);
    common::cia::write_byte(m, 0xbfd100, 0xf7);
    m.step_cycles(10_643);
    assert_eq!(m.floppy.drive(0).cylinder, 0);
    assert_eq!(m.floppy.take_activity(), [true, false, false, false]);
    m.step_cycles(100);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    assert!(!m.floppy.drive(0).motor_on);
    assert!(!m.floppy.drive(0).disk_inserted);
}

#[test]
fn ddrb_release_and_timer_selection_leave_drives_idle() {
    let mut harness = MachineHarness::new();
    let m = &mut harness.machine;
    assert!(m.floppy.set_connections([true; 4]).is_ok());
    common::cia::configure_drive_control_outputs(m);
    common::cia::write_byte(m, 0xbfd100, 0xf7);
    m.step_cycles(2);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    common::cia::write_byte(m, 0xbfd100, 0xf7);
    m.step_cycles(30);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    common::cia::write_byte(m, 0xbfd300, 0xf7); // Release SEL0 via DDRB.
    m.step_cycles(2);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    assert!(!m.floppy.drive(0).selected);
    common::cia::write_byte(m, 0xbfd400, 1);
    common::cia::write_byte(m, 0xbfd500, 0);
    common::cia::write_byte(m, 0xbfde00, 0x07); // Timer A overrides released PB6/SEL3.
    let mut timer_selected_df3 = false;
    for _ in 0..100 {
        m.step_cck();
        timer_selected_df3 |= m.floppy.drive(3).selected;
    }
    assert!(timer_selected_df3);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
}

fn consume_byte(m: &mut machine_loop::A500Machine) {
    m.memory_bus.paula.dskbytr = 0x8001;
    assert_ne!(
        m.memory_bus
            .read_custom_word(custom_reg::paula::REGISTER_DSKBYTR)
            & 0x8000,
        0
    );
}

#[test]
fn captured_selection_does_not_relabel_the_same_cck_cpu_read_and_snapshot_resumes_context() {
    let mut harness = MachineHarness::new();
    assert!(harness.machine.floppy.set_connections([true; 4]).is_ok());
    for index in 0..2 {
        harness
            .machine
            .floppy
            .drive_mut(index)
            .insert_disk(common::nominal_disk());
    }
    common::cia::configure_drive_control_outputs(&mut harness.machine);
    common::cia::write_byte(&mut harness.machine, 0xbfd100, 0x7f);
    common::cia::write_byte(&mut harness.machine, 0xbfd100, 0x77);
    harness.machine.step_cycles(2);
    let configured = harness.machine.save_state();
    let mut coincident = None;
    // Align a real CPU read with the CIA falling E edge rather than assuming
    // that a queued PRB write matures on an arbitrary CPU clock.
    for offset in 0..5 {
        harness.machine.load_state(&configured);
        for _ in 0..offset {
            harness.machine.step_subsystems_cck();
        }
        harness.load_cpu_code(0x1000, &[0x3039, 0x00df, 0xf01a, 0x60fe]);
        let initial = harness.machine.save_state();
        harness.machine.memory_bus.paula.dskbytr = 0x8001;
        let mut until_read = 0;
        while harness.machine.memory_bus.paula.dskbytr & 0x8000 != 0 {
            harness.machine.step_cck();
            until_read += 1;
            assert!(until_read < 100);
        }
        if harness.machine.memory_bus.cia_b.eclock_phase == 2 {
            coincident = Some((initial, until_read));
            break;
        }
    }
    let (initial, until_read) =
        coincident.expect("CPU read must align with one of the five E phases");
    harness.machine.load_state(&initial);
    harness.machine.step_cycles(until_read - 1);
    let m = &mut harness.machine;
    assert_eq!(m.memory_bus.cia_b.eclock_phase, 1);
    assert!(m.memory_bus.cia_b.set_prb(0x6f));
    m.memory_bus.paula.dskbytr = 0x8001;
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    let mut subsystems = m.clone();
    subsystems.step_subsystems_cck();
    assert_eq!(subsystems.floppy.take_activity(), [false; 4]);
    assert!(subsystems.floppy.drive(0).selected && !subsystems.floppy.drive(1).selected);
    subsystems.step_subsystems_cck();
    assert!(!subsystems.floppy.drive(0).selected && subsystems.floppy.drive(1).selected);
    consume_byte(&mut subsystems);
    assert_eq!(subsystems.floppy.take_activity(), [false; 4]);

    m.step_cck();
    assert_eq!(m.memory_bus.cia_b.port_b_output_pins(), 0x6f);
    assert_eq!(m.memory_bus.paula.dskbytr & 0x8000, 0);
    assert!(m.floppy.drive(0).selected); // New controls are still captured for n+1.
    assert!(!m.floppy.drive(1).selected);
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    // Serialize before the pending connector delivery. Physical controls must resume identically without replaying an event.
    let state: machine_loop::A500State =
        serde_json::from_str(&serde_json::to_string(&m.save_state()).unwrap()).unwrap();
    let mut restored = m.clone();
    restored.load_state(&state);
    for machine in [&mut *m, &mut restored] {
        machine.step_subsystems_cck();
        assert!(!machine.floppy.drive(0).selected && machine.floppy.drive(1).selected);
        consume_byte(machine);
    }
    assert_eq!(m.save_state(), restored.save_state());
    assert_eq!(m.floppy.take_activity(), [false; 4]);
    assert_eq!(restored.floppy.take_activity(), [false; 4]);
}
