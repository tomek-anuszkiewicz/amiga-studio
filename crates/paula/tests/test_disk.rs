use paula::Paula;

fn arm(length: u16, control: u16) -> Paula {
    let mut paula = Paula::default();
    assert!(paula.set_dmacon(0x8210));
    assert!(paula.set_adkcon(0x8000 | control));
    assert!(paula.set_dsklen(length));
    paula.step_cck();
    paula.step_cck();
    assert!(!paula.dma_active);
    assert!(paula.set_dsklen(length));
    paula.step_cck();
    paula
}

fn send_bits(paula: &mut Paula, value: u16, count: u8, clocks: usize) {
    for bit in (0..count).rev() {
        paula.pins.disk_read_high = value & (1 << bit) == 0;
        paula.step_cck();
        paula.pins.disk_read_high = true;
        for _ in 1..clocks {
            paula.step_cck();
        }
    }
}

#[test]
fn read_requests_use_the_last_available_disk_slots() {
    // Captured A500 DMAL frames use slot 11 for one word, 9/11 for two.
    for (count, expected) in [(1, 0x80), (2, 0xa0), (3, 0xa8)] {
        let mut paula = arm(0x8003, 0x0500);
        send_bits(&mut paula, 0x4489, 16, 7);
        for _ in 0..count {
            send_bits(&mut paula, 0xffff, 16, 7);
        }
        paula.strobe_sync(0x03c);
        assert_eq!(paula.sync.dmal_frame & 0xff, expected);
    }
}

#[test]
fn read_fifo_resynchronizes_and_counts_incoming_words_before_ram_service() {
    for (control, clocks) in [(0x0500, 7), (0x0400, 14)] {
        let mut paula = arm(0x8004, control);
        paula
            .disk_activity
            .set_recipients([true, false, true, false]);
        send_bits(&mut paula, 0x1234, 16, clocks);
        assert_eq!(paula.disk.buffered_words(), 0);
        assert_eq!(paula.disk_dma_word(), None);
        send_bits(&mut paula, 0x4489, 16, clocks);
        assert_eq!(paula.disk.buffered_words(), 0);
        assert_eq!(paula.interrupts.intreq & 0x1000, 0x1000);
        paula.set_intreq(0x1000);
        send_bits(&mut paula, 0x5a42, 16, clocks);
        assert_eq!(paula.interrupts.intreq & 0x1000, 0);
        send_bits(&mut paula, 0x4489, 16, clocks);
        assert_eq!(paula.disk.buffered_words(), 2);
        assert_eq!(paula.interrupts.intreq & 0x1000, 0x1000);
        assert_read_count(&paula, 2);
        assert_eq!(paula.disk_activity.sequences, [0; 4]);
        check_read_transfer(&mut paula, 0x5a42, 2, 1);
        send_bits(&mut paula, 0xa55a, 16, clocks);
        send_bits(&mut paula, 0xffff, 16, clocks);
        assert_eq!(paula.disk.buffered_words(), 3);
        assert_read_count(&paula, 0);
        assert_eq!(paula.disk_activity.sequences, [1, 0, 1, 0]);
        assert_eq!(paula.peek_dskbytr(), 0xc0ff);
        assert_eq!(paula.read_dskbytr(), 0xc0ff);
        assert_eq!(paula.peek_dskbytr(), 0x40ff);
        assert_eq!(paula.read_dskbytr(), 0x40ff);
        assert_eq!(paula.disk_activity.sequences, [2, 0, 2, 0]);
        paula.strobe_sync(0x03c);
        assert_eq!(paula.sync.dmal_frame & 0xff, 0xa8);
        for (word, events) in [(0x4489, 3), (0xa55a, 4), (0xffff, 5)] {
            check_read_transfer(&mut paula, word, 0, events);
        }
        assert_eq!(paula.disk_dma_word(), None);
        assert_eq!(paula.take_disk_dma_word(), None);
        assert_eq!(paula.disk_activity.sequences, [5, 0, 5, 0]);
        assert!(!paula.dma_active);
        paula.step_cck();
        assert_eq!(paula.interrupts.intreq & 2, 2);
        assert_eq!(paula.peek_dskbytr() & 0x4000, 0);
    }
}

fn assert_read_count(paula: &Paula, input_words: usize) {
    assert_eq!(
        usize::from(paula.dsklen & 0x3fff),
        input_words + paula.disk.buffered_words()
    );
}

fn check_read_transfer(paula: &mut Paula, word: u16, remaining: usize, events: u64) {
    let before = (paula.disk.buffered_words(), paula.dsklen, paula.dskdat);
    let activity = paula.disk_activity.sequences;
    assert_eq!(paula.disk_dma_word(), Some(word));
    assert_eq!(paula.disk_dma_word(), Some(word));
    assert_eq!(
        (paula.disk.buffered_words(), paula.dsklen, paula.dskdat),
        before
    );
    assert_eq!(paula.disk_activity.sequences, activity);
    assert_eq!(paula.take_disk_dma_word(), Some(word));
    assert_eq!(paula.disk_activity.sequences, [events, 0, events, 0]);
    assert_read_count(paula, remaining);
}

#[test]
fn empty_fifo_omits_the_final_word_and_completes_at_assembly() {
    for length in [1, 4] {
        let mut paula = arm(0x8000 | length, 0x0500);
        paula
            .disk_activity
            .set_recipients([true, false, false, false]);
        send_bits(&mut paula, 0x4489, 16, 7);
        for word in [0x9357, 0x2468, 0x5aa5]
            .into_iter()
            .take(usize::from(length - 1))
        {
            send_bits(&mut paula, word, 16, 7);
            assert_eq!(paula.take_disk_dma_word(), Some(word));
        }
        send_bits(&mut paula, 0x3cc3 >> 1, 15, 7);
        assert_read_count(&paula, 1);
        assert_eq!(paula.disk.buffered_words(), 0);
        assert_eq!(paula.intreqr() & 2, 0);
        send_bits(&mut paula, 1, 1, 7);
        assert_eq!(paula.intreqr() & 2, 2);
        assert_read_count(&paula, 0);
        assert!(!paula.dma_active);
        assert!(paula.set_intreq(2));
        send_bits(&mut paula, 0x8bb8, 16, 7);
        paula.strobe_sync(0x03c);
        assert_eq!(paula.sync.dmal_frame & 0xff, 0);
        assert_eq!(paula.disk_dma_word(), None);
        assert_eq!(paula.take_disk_dma_word(), None);
        assert_eq!(paula.disk.buffered_words(), 0);
        assert_eq!(
            paula.disk_activity.sequences,
            [u64::from(length - 1), 0, 0, 0]
        );
        assert_eq!(paula.intreqr() & 2, 0);
    }
}

#[test]
fn pending_read_words_drain_in_order_after_final_assembly() {
    let mut paula = arm(0x8004, 0x0500);
    send_bits(&mut paula, 0x4489, 16, 7);
    for word in [0x9357, 0x2468] {
        send_bits(&mut paula, word, 16, 7);
        assert_eq!(paula.take_disk_dma_word(), Some(word));
    }
    send_bits(&mut paula, 0x5aa5, 16, 7);
    assert_eq!(paula.disk.buffered_words(), 1);
    assert_read_count(&paula, 1);
    send_bits(&mut paula, 0x3cc3, 16, 7);
    assert_read_count(&paula, 0);
    send_bits(&mut paula, 0x8bb8, 16, 7);
    assert_eq!(paula.peek_dskbytr() as u8, 0xb8);
    assert_eq!(paula.disk.buffered_words(), 2);
    paula.strobe_sync(0x03c);
    assert_eq!(paula.sync.dmal_frame & 0xff, 0xa0);
    assert_eq!(paula.disk_dma_word(), Some(0x5aa5));
    assert_eq!(paula.disk_dma_word(), Some(0x5aa5));
    assert_eq!(paula.take_disk_dma_word(), Some(0x5aa5));
    paula.step_cck();
    assert!(paula.dma_active);
    assert_eq!(paula.intreqr() & 2, 0);
    assert_eq!(paula.take_disk_dma_word(), Some(0x3cc3));
    paula.step_cck();
    assert!(!paula.dma_active);
    assert_eq!(paula.intreqr() & 2, 2);
    assert!(paula.set_intreq(2));
    send_bits(&mut paula, 0xa55a, 16, 7);
    paula.strobe_sync(0x03c);
    assert_eq!(paula.sync.dmal_frame & 0xff, 0);
    assert_eq!(paula.intreqr() & 2, 0);
    for _ in 0..2 {
        assert!(paula.set_dsklen(0x8004));
        paula.step_cck();
    }
    assert!(paula.dma_active);
    assert_eq!(paula.disk.buffered_words(), 0);
    assert_eq!(paula.disk_dma_word(), None);
    assert_read_count(&paula, 4);
}

#[test]
fn byte_sync_skips_leading_zeroes_and_word_match_does_not_need_wordsync() {
    let mut paula = arm(0x8002, 0x0200);
    send_bits(&mut paula, 0, 5, 14);
    send_bits(&mut paula, 0xa5, 8, 14);
    send_bits(&mut paula, 0, 3, 14);
    send_bits(&mut paula, 0xd3, 8, 14);
    assert_eq!(paula.take_disk_dma_word(), Some(0xa5d3));
    paula.reset();
    assert!(paula.set_adkcon(0x8100));
    paula.step_cck();
    send_bits(&mut paula, 0x4489, 16, 7);
    assert_eq!(paula.peek_dskbytr() & 0x1000, 0x1000);
    assert_eq!(paula.interrupts.intreq & 0x1000, 0x1000);
    send_bits(&mut paula, 0, 1, 7);
    assert_eq!(paula.peek_dskbytr() & 0x1000, 0);
}

#[test]
fn wordsync_detects_a_second_match_between_software_word_boundaries() {
    let mut paula = arm(0x8002, 0x0500);
    // $448912345678 contains another $4489 ending seven bits after the first.
    // The following sixteen bits are $1A2B, not the software-framed $1234.
    for word in [0x4489, 0x1234, 0x5678] {
        send_bits(&mut paula, word, 16, 7);
    }
    assert_eq!(paula.take_disk_dma_word(), Some(0x1a2b));
}

#[test]
fn fast_changes_preserve_mid_cell_sampling_without_dma() {
    // Slow phase 9 becomes fast phase 3, not phase 0. The opposite change
    // reaches slow phase 7 from fast phase 6. Both must sample immediately.
    for (old_fast, phase, new_fast, matches) in [
        (false, 9, true, true),
        (false, 2, true, true),
        (true, 6, false, true),
        (false, 13, true, false),
    ] {
        let mut paula = Paula::default();
        paula.adkcon = if old_fast { 0x0100 } else { 0 };
        for _ in 0..phase {
            paula.step_cck();
        }
        paula.dsksync = 0;
        paula.adkcon = if new_fast { 0x0100 } else { 0 };
        paula.set_intreq(0x1000);
        paula.step_cck();
        assert_eq!(paula.intreqr() & 0x1000 != 0, matches);
        assert_eq!(paula.peek_dskbytr() & 0x1000 != 0, matches);
        assert!(!paula.dma_active);
        assert_eq!(paula.disk.buffered_words(), 0);
    }
}

#[test]
fn write_fifo_drains_msb_first_after_dma_count_reaches_zero() {
    for (control, clocks) in [(0x0100, 7), (0, 14)] {
        let mut paula = arm(0xc003, control);
        paula
            .disk_activity
            .set_recipients([false, true, false, false]);
        let words = [0xa55a, 0x8001, 0xffff];
        // All three queued register commits enter the FIFO on the next CCK.
        for word in words {
            assert!(paula.set_dskdat(word));
        }
        paula.step_cck();
        assert_eq!(paula.disk.buffered_words(), 3);
        assert_eq!(paula.disk_activity.sequences, [0; 4]);
        assert_eq!(paula.dsklen & 0x3fff, 0);
        assert!(!paula.dma_active);
        assert_eq!(paula.interrupts.intreq & 2, 2);
        for word in words {
            for bit in (0..16).rev() {
                paula.step_cck();
                assert!(paula.pins.disk_write_enable);
                assert_eq!(!paula.pins.disk_write_high, word & (1 << bit) != 0);
                for _ in 1..clocks {
                    paula.step_cck();
                    assert!(paula.pins.disk_write_high, "one CCK per transition pulse");
                }
            }
        }
        paula.step_cck();
        assert!(!paula.pins.disk_write_enable);
        assert_eq!(paula.disk.buffered_words(), 0);
        assert_eq!(paula.disk_activity.sequences, [0, 3, 0, 0]);
    }
}

#[test]
fn dma_disable_suppresses_requests_and_abort_cancels_buffered_output() {
    let mut paula = arm(0xc004, 0x0100);
    paula.strobe_sync(0x03c);
    assert_eq!(paula.sync.dmal_frame & 0xff, 0xfc);
    assert!(paula.set_dmacon(0x0010));
    paula.step_cck();
    paula.step_cck();
    paula.strobe_sync(0x03c);
    assert_eq!(paula.sync.dmal_frame & 0xff, 0);
    assert!(paula.set_dskdat(0xffff));
    paula.step_cck();
    assert_eq!(
        paula.disk.buffered_words(),
        1,
        "accepted word remains buffered"
    );
    assert!(paula.set_dsklen(0x4000));
    paula.step_cck();
    assert_eq!(paula.disk.buffered_words(), 0);
    assert!(!paula.pins.disk_write_enable);
    assert!(!paula.dma_armed);
    assert!(paula.set_dsklen(0x8000));
    paula.step_cck();
    assert!(paula.set_dsklen(0x8000));
    paula.step_cck();
    assert!(!paula.dma_active);
    assert_eq!(paula.interrupts.intreq & 2, 2);
}
