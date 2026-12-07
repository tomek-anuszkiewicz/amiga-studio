//! HRM Appendix F: serial transfer.

mod common;

use cia::Cia;
use common::{capture, cnt_edge};

#[test]
fn serial_input_publishes_only_a_full_msb_first_byte() {
    let mut cia = Cia::new();
    assert!(cia.set_icr(0x88));
    capture(&mut cia);
    for value in [0xa6, 0x35] {
        let old = cia.sdr();
        for bit in (0..8).rev() {
            cnt_edge(&mut cia, value & (1 << bit) != 0);
            if bit != 0 {
                assert_eq!(cia.sdr(), old);
                assert!(!cia.irq_pending());
            }
        }
        assert_eq!(cia.sdr(), value);
        assert_eq!(cia.icr(), 0x88);
    }
}

#[test]
fn serial_output_buffers_the_next_byte_without_replacing_active_bits() {
    let mut cia = Cia::new();
    cia.ta_latch = 1;
    cia.ta_counter = 1;
    assert!(cia.set_cra(0x40));
    capture(&mut cia);
    assert!(cia.set_sdr(0xa6));
    capture(&mut cia);
    assert!(cia.set_cra(0x41));
    capture(&mut cia);
    let mut bits = Vec::new();
    let mut serial_interrupts = 0;
    for _ in 0..400 {
        let clock_before = cia.pins.cnt_output_high;
        cia.step_cck();
        if !clock_before && cia.pins.cnt_output_high {
            bits.push(cia.pins.sp_output_high);
            if bits.len() == 3 {
                assert!(cia.set_sdr(0x35));
            }
        }
        if cia.icr() & 8 != 0 {
            serial_interrupts += 1;
        }
    }
    let expected: Vec<bool> = [0xa6, 0x35]
        .into_iter()
        .flat_map(|value| (0..8).rev().map(move |bit| value & (1 << bit) != 0))
        .collect();
    assert_eq!(bits, expected);
    assert_eq!(serial_interrupts, 2);
    assert!(cia.pins.cnt_output_high);
    assert!(cia.set_cra(0));
    capture(&mut cia);
    assert!(cia.pins.sp_output_high);
    cnt_edge(&mut cia, false);
    assert_eq!(cia.icr() & 8, 0, "direction change discards partial state");
}
