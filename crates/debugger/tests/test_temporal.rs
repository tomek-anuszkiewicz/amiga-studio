#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::CpuState;
use debugger::temporal::{TemporalHistory, PAL_FRAME_CCK};

#[test]
fn test_temporal_history_wrapping_and_resizing() {
    let mut history = TemporalHistory::new(100);
    assert_eq!(history.capacity(), 100);

    let mut state = CpuState::default();

    // Record 150 items into capacity of 100
    for i in 0..150 {
        state.set_d_long(0, i as u32);
        history.record(
            i as u64 * 10,
            0x1000 + (i as u32) * 2,
            0x4E71,
            state.clone(),
        );
    }

    assert_eq!(history.len(), 100);
    assert_eq!(history.total_recorded(), 150);

    // Oldest entry should have D0 = 50, CCK = 500
    let oldest = history.get_chronological(0).unwrap();
    assert_eq!(oldest.cck, 500);
    assert_eq!(oldest.state.d_long(0), 50);

    // Newest entry should have D0 = 149, CCK = 1490
    let newest = history.get_chronological(99).unwrap();
    assert_eq!(newest.cck, 1490);
    assert_eq!(newest.state.d_long(0), 149);

    // Resize up to 200: all 100 items should be retained
    history.set_capacity(200);
    assert_eq!(history.capacity(), 200);
    assert_eq!(history.len(), 100);
    assert_eq!(history.get_chronological(0).unwrap().cck, 500);

    // Resize down to 50: newest 50 should be retained
    history.set_capacity(50);
    assert_eq!(history.capacity(), 50);
    assert_eq!(history.len(), 50);
    assert_eq!(history.get_chronological(0).unwrap().cck, 1000); // 150 - 50 = 100 -> cck 1000
    assert_eq!(history.get_chronological(49).unwrap().cck, 1490);
}

#[test]
fn test_temporal_history_scrub_boundary_clamping() {
    let mut history = TemporalHistory::new(50);
    let state = CpuState::default();

    for i in 0..20 {
        history.record(i as u64 * 1000, 0x1000, 0x4E71, state.clone());
    }

    // Step back beyond start -> clamps to 0
    let idx = history.step_back_n(100).unwrap();
    assert_eq!(idx, 0);
    assert_eq!(history.scrub_cursor, Some(0));

    // Step back again at 0 -> stays at 0
    let idx2 = history.step_back_n(5).unwrap();
    assert_eq!(idx2, 0);

    // Step forward past head -> returns None (resets to live head)
    let fwd = history.step_forward_n(100);
    assert_eq!(fwd, None);
    assert_eq!(history.scrub_cursor, None);
}

#[test]
fn test_temporal_history_seek_cck_edge_cases() {
    let mut history = TemporalHistory::new(100);

    // Empty history seek
    assert_eq!(history.find_closest_cck(1000), None);

    let state = CpuState::default();
    history.record(100, 0x1000, 0x4E71, state.clone());

    // Single item seek
    assert_eq!(history.find_closest_cck(50), Some(0));
    assert_eq!(history.find_closest_cck(100), Some(0));
    assert_eq!(history.find_closest_cck(200), Some(0));

    // Multiple items
    history.record(200, 0x1002, 0x4E71, state.clone());
    history.record(300, 0x1004, 0x4E71, state);

    assert_eq!(history.find_closest_cck(90), Some(0));
    assert_eq!(history.find_closest_cck(140), Some(0));
    assert_eq!(history.find_closest_cck(160), Some(1));
    assert_eq!(history.find_closest_cck(240), Some(1));
    assert_eq!(history.find_closest_cck(260), Some(2));
    assert_eq!(history.find_closest_cck(290), Some(2));
    assert_eq!(history.find_closest_cck(500), Some(2));
}

#[test]
fn test_temporal_history_clear_and_cursor() {
    let mut history = TemporalHistory::new(10);
    let state = CpuState::default();
    history.record(100, 0x1000, 0x4E71, state);
    assert_eq!(history.len(), 1);
    history.clear();
    assert_eq!(history.len(), 0);
    assert_eq!(history.scrub_cursor, None);
}

#[test]
fn test_temporal_history_capacity_and_navigation() {
    let mut history = TemporalHistory::new(250_000);
    assert_eq!(history.capacity(), 250_000);
    assert!(history.is_recording());

    let mut state = CpuState::default();

    // Record 100 frames with CCK advancing by 1000 each
    for i in 0..100 {
        let cck = (i as u64) * 1000;
        let pc = 0x001000 + (i as u32) * 2;
        state.set_d_long(0, i as u32);
        history.record(cck, pc, 0x4E71, state.clone());
    }

    assert_eq!(history.len(), 100);
    assert_eq!(history.total_recorded(), 100);

    // Multi-granularity navigation: at live head, scrub_cursor is None
    assert_eq!(history.scrub_cursor, None);

    // Step back 10 instructions
    let pos10 = history.step_back_n(10).unwrap();
    assert_eq!(pos10, 89);
    assert_eq!(history.scrub_cursor, Some(89));

    // Step forward 5 instructions
    let pos5 = history.step_forward_n(5).unwrap();
    assert_eq!(pos5, 94);

    // Step back 1 PAL frame (~70,824 CCKs) -> from cck=94000 to cck=23176 (frame ~23)
    let frame_back_idx = history.step_frame_back(PAL_FRAME_CCK).unwrap();
    assert_eq!(frame_back_idx, 23);

    // Step forward 1 PAL frame -> from cck=23000 to cck=93824 (frame ~94)
    let frame_fwd_idx = history.step_frame_forward(PAL_FRAME_CCK).unwrap();
    assert_eq!(frame_fwd_idx, 94);

    // Test find_closest_cck binary search
    assert_eq!(history.find_closest_cck(50_000), Some(50));
    assert_eq!(history.find_closest_cck(50_400), Some(50));
    assert_eq!(history.find_closest_cck(50_700), Some(51));

    // Test dynamic capacity resizing
    history.set_capacity(50);
    assert_eq!(history.capacity(), 50);
    assert_eq!(history.len(), 50); // Kept 50 newest frames

    // Test recording toggle
    history.set_recording(false);
    assert!(!history.is_recording());
    history.record(200_000, 0x002000, 0x4E71, state);
    assert_eq!(history.len(), 50); // Not recorded when paused!
}

#[test]
fn test_temporal_history_ring_buffer() {
    let mut history = TemporalHistory::new(4);
    assert_eq!(history.len(), 0);
    assert!(history.is_empty());

    let state = cpu::CpuState::default();

    // Push 3 entries
    history.record(10, 0x1000, 0x4E71, state.clone());
    history.record(20, 0x1002, 0x4E71, state.clone());
    history.record(30, 0x1004, 0x4E71, state.clone());

    assert_eq!(history.len(), 3);
    assert_eq!(history.total_recorded(), 3);
    assert_eq!(history.get_chronological(0).unwrap().cck, 10);
    assert_eq!(history.get_chronological(1).unwrap().cck, 20);
    assert_eq!(history.get_chronological(2).unwrap().cck, 30);

    // Push 2 more entries to trigger wraparound in buffer of capacity 4
    history.record(40, 0x1006, 0x4E71, state.clone());
    history.record(50, 0x1008, 0x4E71, state.clone());

    assert_eq!(history.len(), 4);
    assert_eq!(history.total_recorded(), 5);

    // Oldest surviving entry is now cck=20
    assert_eq!(history.get_chronological(0).unwrap().cck, 20);
    assert_eq!(history.get_chronological(1).unwrap().cck, 30);
    assert_eq!(history.get_chronological(2).unwrap().cck, 40);
    assert_eq!(history.get_chronological(3).unwrap().cck, 50);

    history.clear();
    assert_eq!(history.len(), 0);
    assert_eq!(history.total_recorded(), 0);
}
