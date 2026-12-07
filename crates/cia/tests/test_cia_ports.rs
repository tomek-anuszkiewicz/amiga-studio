//! HRM Appendix F: parallel port outputs and handshaking.

mod common;

use cia::Cia;
use common::{capture, e_tick};

#[test]
fn timer_idle_steps_preserve_pending_port_write_notifications() {
    let mut cia = Cia::new();
    assert!(cia.set_ddrb(0xff));
    assert!(cia.set_prb(0xa5));
    capture(&mut cia);
    assert!(cia.prb_mutated);
    for _ in 0..10 {
        cia.step_cck();
        assert!(cia.prb_mutated);
        assert_eq!(cia.port_b_output_pins(), 0xa5);
    }
}

#[test]
fn port_access_strobes_pc_on_third_e_cycle_and_flag_is_edge_sensitive() {
    for write in [false, true] {
        let mut cia = Cia::new();
        assert_eq!(cia.prb_debug(), 0xff);
        for _ in 0..4 {
            e_tick(&mut cia);
            assert!(cia.pins.pc_high);
        }
        if write {
            assert!(cia.set_prb(0xa5));
            capture(&mut cia);
        } else {
            assert_eq!(cia.prb(), 0xff);
        }
        for high in [true, true, false, true] {
            e_tick(&mut cia);
            assert_eq!(cia.pins.pc_high, high);
        }
        cia.receive_flag_pin(false);
        assert_eq!(cia.icr(), 0x10);
        cia.receive_flag_pin(false);
        assert_eq!(cia.icr(), 0);
        cia.receive_flag_pin(true);
        cia.receive_flag_pin(false);
        assert_eq!(cia.icr(), 0x10);
    }
}

#[test]
fn port_b_output_notifications_apply_direction_per_pin() {
    let mut cia = Cia::new();
    assert!(cia.set_ddrb(0x0f));
    assert!(cia.set_prb(0x5a));
    assert!(!cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0xff);
    capture(&mut cia);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0xfa);
    cia.prb_mutated = false;
    assert!(cia.set_prb(0));
    capture(&mut cia);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0xf0);
    cia.prb_mutated = false;
    assert!(cia.set_ddrb(0));
    capture(&mut cia);
    assert!(cia.prb_mutated);
    assert_eq!(cia.port_b_output_pins(), 0xff);
}
