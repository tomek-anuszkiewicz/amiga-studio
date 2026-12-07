#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cpu::CpuState;
use debugger::trace::{TraceRingBuffer, TRACE_BUFFER_SIZE};

#[test]
fn test_trace_ring_buffer_wrapping_and_indexing() {
    let mut trace = TraceRingBuffer::new();
    assert!(trace.is_empty());
    assert_eq!(trace.len(), 0);

    let state = CpuState::default();

    // 1. Fill exactly TRACE_BUFFER_SIZE entries (1024)
    for i in 0..TRACE_BUFFER_SIZE {
        trace.record(
            i as u64,
            0x1000 + (i as u32) * 2,
            0x4E71,
            format!("NOP #{}", i),
            state.clone(),
        );
    }
    assert_eq!(trace.len(), TRACE_BUFFER_SIZE);
    assert!(!trace.is_empty());
    assert_eq!(trace.get(0).unwrap().cck, 0);
    assert_eq!(trace.get(TRACE_BUFFER_SIZE - 1).unwrap().cck, 1023);

    // 2. Overwrite 100 entries (total 1124 recorded)
    for i in 0..100 {
        trace.record(
            (1024 + i) as u64,
            0x2000 + (i as u32) * 2,
            0x4E75,
            format!("RTS #{}", i),
            state.clone(),
        );
    }
    assert_eq!(trace.len(), TRACE_BUFFER_SIZE);

    // Chronological index 0 should now be entry 100 (cck = 100)
    assert_eq!(trace.get(0).unwrap().cck, 100);
    // Chronological index 1023 should be entry 1123 (cck = 1123)
    assert_eq!(trace.get(TRACE_BUFFER_SIZE - 1).unwrap().cck, 1123);

    // Out of bounds
    assert!(trace.get(TRACE_BUFFER_SIZE).is_none());

    // 3. Clear
    trace.clear();
    assert_eq!(trace.len(), 0);
    assert!(trace.is_empty());
}
