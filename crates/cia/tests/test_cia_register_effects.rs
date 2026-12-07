mod common;

use cia::Cia;
use common::capture;
#[test]
fn force_load_is_a_strobe_and_reads_as_zero() {
    let mut cia = Cia::new();
    assert!(cia.set_talo(0x34));
    capture(&mut cia);
    assert!(cia.set_tahi(0x12));
    capture(&mut cia);
    cia.ta_counter = 0;
    assert!(cia.set_cra(0x10));
    capture(&mut cia);
    assert_eq!(cia.ta_counter, 0x1234);
    // HRM Appendix F, Control Register A/B: LOAD has no data storage.
    assert_eq!(cia.cra() & 0x10, 0);
    assert_eq!(cia.cra() & 0x10, 0);

    assert!(cia.set_tblo(0x78));
    capture(&mut cia);
    assert!(cia.set_tbhi(0x56));
    capture(&mut cia);
    cia.tb_counter = 0;
    assert!(cia.set_crb(0x10));
    capture(&mut cia);
    assert_eq!(cia.tb_counter, 0x5678);
    assert_eq!(cia.crb() & 0x10, 0);
    assert_eq!(cia.crb() & 0x10, 0);
}

#[test]
fn writing_tod_middle_stops_time_until_low_byte_write() {
    let mut cia = Cia::new();
    assert!(cia.set_todlo(0x12));
    capture(&mut cia);
    assert!(cia.set_todmid(0x34));
    capture(&mut cia);
    // HRM Appendix F, TOD: any time write stops it until the LSB is written.
    assert!(cia.tod_halted);
    let before_tick = cia.tod;
    cia.tick_tod();
    assert_eq!(cia.tod, before_tick);
    assert!(cia.set_todlo(0x56));
    capture(&mut cia);
    assert!(!cia.tod_halted);
    cia.tick_tod();
    assert_eq!(cia.tod, 0x3457);
}

#[test]
fn enabling_a_pending_source_asserts_the_master_interrupt() {
    let mut cia = Cia::new();
    cia.trigger_icr(0x08);
    assert_eq!(cia.icr_debug(), 0x08);
    assert!(cia.set_icr(0x88));
    assert!(!cia.irq_pending());
    capture(&mut cia);
    assert!(cia.irq_pending());
    assert_eq!(cia.icr(), 0x88);
    assert!(!cia.irq_pending());
}

#[test]
fn timer_high_write_loads_and_starts_one_shot_timers() {
    for timer_b in [false, true] {
        let mut cia = Cia::new();
        if timer_b {
            assert!(cia.set_crb(0x08));
            assert!(cia.set_tblo(2));
        } else {
            assert!(cia.set_cra(0x08));
            assert!(cia.set_talo(2));
        }
        capture(&mut cia);
        // HRM Appendix F, one-shot: high-byte write starts regardless of START.
        if timer_b {
            assert!(cia.set_tbhi(0));
        } else {
            assert!(cia.set_tahi(0));
        }
        capture(&mut cia);
        if timer_b {
            assert_eq!(cia.crb() & 1, 1);
            assert_eq!(cia.tb_counter, 2);
        } else {
            assert_eq!(cia.cra() & 1, 1);
            assert_eq!(cia.ta_counter, 2);
        }
        for _ in 0..3 {
            cia.step_cck();
        }
        assert_eq!(
            if timer_b {
                cia.tb_counter
            } else {
                cia.ta_counter
            },
            1
        );
    }
}

#[test]
fn unused_cra_bit_is_not_stored_or_read_back() {
    let mut cia = Cia::new();
    // HRM Appendix F, CRA: unused bits are unaffected by write and read zero.
    assert!(cia.set_cra(0x80));
    capture(&mut cia);
    assert_eq!(cia.cra(), 0);
    assert_eq!(cia.cra, 0);
}

#[test]
fn tod_alarm_is_write_only_and_counter_wrap_preserves_the_read_latch() {
    let mut cia = Cia::new();
    assert!(cia.set_todhi(0xff));
    assert!(cia.set_todmid(0xff));
    assert!(cia.set_todlo(0xfe));
    capture(&mut cia);
    assert_eq!(cia.tod, 0xfffffe);
    assert!(cia.set_crb(0x80));
    // The pending alarm selection leaves this time-mode read eligible to latch.
    assert_eq!(cia.todhi(), 0xff);
    capture(&mut cia);
    assert!(cia.set_todhi(0));
    assert!(cia.set_todmid(0));
    assert!(cia.set_todlo(0));
    assert!(cia.set_icr(0x84));
    capture(&mut cia);
    assert_eq!(cia.todhi(), 0xff, "alarm mode still reads the held time");
    capture(&mut cia);
    for expected in [0xffffff, 0] {
        cia.receive_tod_pin(false);
        cia.receive_tod_pin(true);
        assert_eq!(cia.tod, expected);
        cia.receive_tod_pin(true);
        assert_eq!(cia.tod, expected, "a held input does not count again");
    }
    assert_eq!(cia.icr_debug(), 0x84);
    assert_eq!(cia.todhi(), 0xff);
    assert_eq!(cia.todmid(), 0xff);
    assert_eq!(cia.todlo(), 0xfe);
    capture(&mut cia);
    assert_eq!(cia.todlo(), 0);
    assert_eq!(cia.icr(), 0x84);
    assert!(!cia.irq_pending());

    assert!(cia.set_crb(0));
    capture(&mut cia);
    assert!(cia.set_todhi(0x65));
    assert!(cia.set_todlo(0));
    capture(&mut cia);
    assert!(cia.set_crb(0x80));
    capture(&mut cia);

    // CRB still selects the alarm when this high-byte read occurs.
    assert!(cia.set_crb(0));
    assert_eq!(cia.todhi(), 0x65, "alarm mode still reads the live time");
    capture(&mut cia);
    cia.receive_tod_pin(false);
    cia.receive_tod_pin(true);
    assert_eq!(
        cia.todlo(),
        1,
        "the high-byte read left the counter visible"
    );
}

#[test]
fn every_interrupt_source_retains_masked_requests_and_acknowledges_together() {
    for source in [1u8, 2, 4, 8, 16] {
        let mut cia = Cia::new();
        cia.trigger_icr(0x1f);
        assert_eq!(cia.icr_debug(), 0x1f);
        assert!(!cia.irq_pending());
        assert!(cia.set_icr(0x80 | source));
        capture(&mut cia);
        assert_eq!(cia.icr_debug(), 0x9f);
        assert!(cia.set_icr(source));
        capture(&mut cia);
        assert_eq!(cia.icr(), 0x9f, "mask clear does not acknowledge a request");
        assert_eq!(cia.icr_debug(), 0);
        cia.trigger_icr(source);
        assert_eq!(cia.icr(), source);
        cia.reset();
        assert_eq!(cia.icr_debug(), 0);
        assert_eq!(cia.icr_mask, 0);
    }
}
