//! HRM Appendix F: timer modes.

mod common;

use cia::Cia;
use common::{capture, cnt_edge, e_tick};

#[test]
fn timer_a_selects_positive_cnt_edges_and_reloads_after_zero() {
    let mut cia = Cia::new();
    cia.ta_counter = 2;
    cia.ta_latch = 2;
    assert!(cia.set_cra(0x21));
    capture(&mut cia);
    for _ in 0..4 {
        e_tick(&mut cia);
    }
    assert_eq!(cia.ta_counter, 2);
    for expected in [1, 0, 2] {
        cnt_edge(&mut cia, true);
        assert_eq!(cia.ta_counter, expected);
    }
    assert_eq!(cia.icr(), 1);
    cia.receive_serial_pins(true, true);
    cia.step_cck();
    assert_eq!(cia.ta_counter, 2, "held CNT is not another count");
}

#[test]
fn all_timer_b_clock_sources_include_cnt_gated_cascade() {
    for (control, after_low, after_edge, after_high) in [
        (0x01, 1, 1, 0),
        (0x21, 4, 3, 3),
        (0x41, 1, 1, 0),
        (0x61, 4, 4, 3),
    ] {
        let mut cia = Cia::new();
        cia.ta_counter = 0;
        cia.ta_latch = 0;
        cia.tb_counter = 4;
        cia.tb_latch = 4;
        assert!(cia.set_cra(1));
        assert!(cia.set_crb(control));
        capture(&mut cia);
        cia.receive_serial_pins(true, false);
        for _ in 0..3 {
            e_tick(&mut cia);
        }
        assert_eq!(cia.tb_counter, after_low, "control {control:x}");
        cia.receive_serial_pins(true, true);
        cia.step_cck();
        assert_eq!(cia.tb_counter, after_edge, "control {control:x}");
        e_tick(&mut cia);
        assert_eq!(cia.tb_counter, after_high, "control {control:x}");
    }
}

#[test]
fn timer_outputs_override_input_direction_and_support_toggle_and_pulse() {
    let mut cia = Cia::new();
    cia.ta_counter = 1;
    cia.ta_latch = 1;
    cia.tb_counter = 1;
    cia.tb_latch = 1;
    assert!(cia.set_cra(0x07));
    assert!(cia.set_crb(0x07));
    capture(&mut cia);
    assert_eq!(cia.ddrb(), 0);
    assert_eq!(cia.prb_debug() & 0xc0, 0xc0);
    e_tick(&mut cia);
    assert_eq!(cia.prb_debug() & 0xc0, 0xc0);
    e_tick(&mut cia);
    assert_eq!(cia.port_b_output_pins() & 0xc0, 0);
    assert_eq!(cia.prb_debug() & 0xc0, 0);
    e_tick(&mut cia);
    e_tick(&mut cia);
    assert_eq!(cia.prb_debug() & 0xc0, 0xc0);

    cia.reset();
    cia.ta_counter = 0;
    cia.tb_counter = 0;
    assert!(cia.set_cra(0x0b));
    assert!(cia.set_crb(0x0b));
    capture(&mut cia);
    assert_eq!(cia.port_b_output_pins() & 0xc0, 0);
    e_tick(&mut cia);
    assert_eq!(cia.cra() & 1, 0);
    assert_eq!(cia.crb() & 1, 0);
    for _ in 0..5 {
        assert_eq!(cia.port_b_output_pins() & 0xc0, 0xc0);
        cia.step_cck();
    }
    assert_eq!(cia.port_b_output_pins() & 0xc0, 0);
    assert_eq!(cia.icr() & 3, 3);
}

#[test]
fn cnt_one_shot_pulses_expire_between_eclock_edges() {
    let mut cia = Cia::new();
    cia.ta_counter = 0;
    cia.tb_counter = 0;
    cia.receive_serial_pins(true, false);
    assert!(cia.set_cra(0x2b));
    assert!(cia.set_crb(0x2b));
    capture(&mut cia);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0x3f);
    cia.prb_mutated = false;

    // CNT starts both pulses at phase 3, so expiry is also outside an E edge.
    cia.receive_serial_pins(true, true);
    cia.step_cck();
    assert_eq!(cia.eclock_phase, 3);
    assert_eq!(cia.cra() & 1, 0);
    assert_eq!(cia.crb() & 1, 0);
    assert_eq!(cia.icr(), 3);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0xff);
    cia.prb_mutated = false;
    let checkpoint = cia.clone();
    for phase in [4, 0, 1, 2] {
        cia.step_cck();
        assert_eq!(cia.eclock_phase, phase);
        assert_eq!(cia.port_b_output_pins(), 0xff);
        assert!(!cia.prb_mutated);
    }
    cia.step_cck();
    assert_eq!(cia.eclock_phase, 3);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0x3f);

    let mut restored = checkpoint;
    for _ in 0..5 {
        restored.step_cck();
    }
    assert!(restored.prb_mutated);
    assert_eq!(restored.port_b_output_pins(), 0x3f);
    assert_eq!(restored, cia);
}

#[test]
fn enabling_timer_port_outputs_reveals_hidden_pulse_and_toggle_state() {
    for (control, expected) in [(0x29, 0xc0), (0x2d, 0)] {
        let mut cia = Cia::new();
        cia.ta_counter = 0;
        cia.tb_counter = 0;
        cia.receive_serial_pins(true, false);
        assert!(cia.set_ddrb(0xff));
        assert!(cia.set_cra(control));
        assert!(cia.set_crb(control));
        capture(&mut cia);
        assert!(cia.prb_mutated);
        assert_eq!(cia.port_b_output_pins(), 0);
        cia.prb_mutated = false;

        cia.receive_serial_pins(true, true);
        cia.step_cck();
        assert_eq!(cia.icr(), 3);
        assert!(!cia.prb_mutated);
        assert_eq!(cia.port_b_output_pins(), 0);

        // Keep the stopped one-shot state and expose its existing waveform.
        assert!(cia.set_cra((control & !1) | 2));
        assert!(cia.set_crb((control & !1) | 2));
        capture(&mut cia);
        assert_eq!(cia.port_b_output_pins(), expected);
        assert!(cia.prb_mutated);
        cia.prb_mutated = false;
        cia.step_cck();
        assert_eq!(cia.port_b_output_pins(), 0);
        assert_eq!(cia.prb_mutated, expected != 0);
    }
}
