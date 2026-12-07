#![allow(dead_code)]

use cia::Cia;

pub fn capture(cia: &mut Cia) {
    cia.step_cck();
    while cia.eclock_phase != 2 {
        cia.step_cck();
    }
}

pub fn e_tick(cia: &mut Cia) {
    cia.step_cck();
    while cia.eclock_phase != 0 {
        cia.step_cck();
    }
}

pub fn cnt_edge(cia: &mut Cia, data: bool) {
    cia.receive_serial_pins(data, false);
    cia.step_cck();
    cia.receive_serial_pins(data, true);
    cia.step_cck();
}
