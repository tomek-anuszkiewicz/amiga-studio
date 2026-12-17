#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/binary_fixture.rs"]
mod binary_fixture;

use binary_fixture::LoadBinaryFixture;
use debugger::DebuggerSession;

#[test]
fn test_debugger_session_full_lifecycle() {
    let mut session = DebuggerSession::new();
    assert_eq!(session.studio.instructions_executed, 0);
    assert!(!session.machine.running);

    // Load binary code: NOP, NOP, RTS
    let code: [u8; 6] = [0x4E, 0x71, 0x4E, 0x71, 0x4E, 0x75];
    let written = session.load_binary(0x001000, &code, true).unwrap();
    assert_eq!(written, 6);

    assert!(!session.studio.temporal.is_recording());
    session.studio.temporal.set_recording(true); // Enable temporal for time-travel assertions

    // Memory diff snapshot test
    session.control().capture_memory_snapshot(0x001000);
    assert_eq!(session.studio.prev_hex_bytes[0], 0x4E);
    assert_eq!(session.studio.prev_hex_bytes[1], 0x71);

    // Step 1 instruction
    session.control().step_instruction();
    assert_eq!(session.studio.instructions_executed, 1);
    assert!(session.studio.prev_cpu_state.is_some());
    assert_eq!(session.studio.temporal.len(), 1);

    // Step CCK
    let prev_cck = session.studio.debugger.current_cck;
    session.control().step_cck();
    assert_eq!(session.studio.debugger.current_cck, prev_cck + 1);

    // Time travel
    session.control().step_backward();
    assert_eq!(session.studio.temporal.scrub_cursor, Some(0));
    assert!(
        !session.machine.cpu.state.micro().current_steps.is_empty(),
        "Scrubbing backward must re-hydrate CPU micro-steps via restore_state"
    );

    session.control().step_forward();
    assert_eq!(session.studio.temporal.scrub_cursor, None); // Live head
    assert!(
        !session.machine.cpu.state.micro().current_steps.is_empty(),
        "Returning to live head must re-hydrate CPU micro-steps via restore_state"
    );

    // Free run slice
    session.toggle_run();
    assert!(session.machine.running);
    let ran = session.control().run_slice(5);
    assert!(ran > 0);

    // Warm reset
    session.reset_warm();
    assert!(!session.machine.running);
    assert!(session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());

    // Cold reset
    session.reset();
    assert_eq!(session.studio.instructions_executed, 0);
    assert_eq!(session.studio.temporal.len(), 0);
    assert_eq!(session.studio.debugger.trace.len(), 0);
    assert!(session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());
}

#[test]
fn test_session_traces_unsigned_compare_and_exchange_and_stops_before_sentinel() {
    const DATA_ADDRESS: u32 = 0x2000;
    const STOP_ADDRESS: u32 = 0x1010;
    const INITIAL_D2: u32 = 0x1234_5678;
    const RUN_BUDGET_CCK: usize = 256;

    let code = [
        0x30, 0x10, // $1000 MOVE.W (A0),D0
        0x32, 0x28, 0x00, 0x02, // $1002 MOVE.W 2(A0),D1
        0xB0, 0x41, // $1006 CMP.W D1,D0
        0x63, 0x06, // $1008 BLS.S $1010 (skip the swap if D0 is lower or equal)
        0x30, 0x81, // $100A MOVE.W D1,(A0)
        0x31, 0x40, 0x00, 0x02, // $100C MOVE.W D0,2(A0)
        0x74, 0x2A, // $1010 MOVEQ #42,D2
        0x60, 0xFE, // $1012 BRA.S $1012
    ];

    for (input, next_pc) in [([0x8000, 0x0003], 0x100A), ([0x0003, 0x8000], STOP_ADDRESS)] {
        let mut session = DebuggerSession::new();
        session.load_binary(0x1000, &code, true).unwrap();
        session.machine.cpu.state.set_a_long(0, DATA_ADDRESS);
        session.machine.cpu.state.set_d_long(2, INITIAL_D2);
        let memory = &mut session.machine.memory_bus.memory;
        memory.write_word_debug(DATA_ADDRESS, input[0]);
        memory.write_word_debug(DATA_ADDRESS + 2, input[1]);

        for _ in 0..4 {
            session.control().step_instruction();
        }
        let trace = session.studio.debugger.trace.entries();
        assert_eq!(
            trace
                .iter()
                .map(|entry| (entry.pc, entry.opcode))
                .collect::<Vec<_>>(),
            [
                (0x1000, 0x3010),
                (0x1002, 0x3228),
                (0x1006, 0xB041),
                (0x1008, 0x6306)
            ],
            "instruction trace for {input:04X?}"
        );
        assert!(trace.windows(2).all(|pair| pair[0].cck < pair[1].cck));
        assert_eq!(
            session.machine.cpu.state.instruction_pc(),
            next_pc,
            "next PC for {input:04X?}"
        );

        session
            .studio
            .debugger
            .breakpoints
            .add_pc_breakpoint(STOP_ADDRESS);
        session.toggle_run();
        assert!(session.machine.running);
        session.control().run_slice(RUN_BUDGET_CCK);
        assert!(
            !session.machine.running,
            "breakpoint missed for {input:04X?}"
        );
        assert_eq!(session.machine.cpu.state.instruction_pc(), STOP_ADDRESS);
        assert_eq!(session.machine.cpu.state.d_long(2), INITIAL_D2);
        assert_eq!(session.studio.debugger.trace.entries(), trace);
        assert_eq!(
            [
                session.bus().read_word_debug(DATA_ADDRESS),
                session.bus().read_word_debug(DATA_ADDRESS + 2)
            ],
            [0x0003, 0x8000],
            "RAM after running with {input:04X?}"
        );
    }
}

#[test]
fn test_debugger_session_reset_and_overlay_lifecycle() {
    let mut session = DebuggerSession::new();
    // Default session creation begins with cold reset -> overlay active
    assert!(session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());

    // Loading binary via inject_binary().unwrap() disengages boot overlay for synthetic test execution
    let code: [u8; 4] = [0x4E, 0x71, 0x4E, 0x71]; // NOP, NOP
    session.load_binary(0x001000, &code, true).unwrap();
    assert!(!session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());

    // Warm reset re-engages overlay per hardware reality
    session.reset_warm();
    assert!(session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());

    // Loading another binary disengages overlay again
    session.load_binary(0x001000, &code, true).unwrap();
    assert!(!session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());

    // Cold reset re-engages overlay per hardware reality
    session.reset();
    assert!(session
        .machine
        .memory_bus
        .memory
        .is_low_memory_overlay_active());
}

#[test]
fn test_lea_step_instruction() {
    let mut session = DebuggerSession::new();
    let code: [u8; 8] = [
        0x41, 0xF9, 0x00, 0x00, 0x20, 0x00, // LEA ($002000).L, A0
        0x42, 0x40, // CLR.W D0
    ];
    session.load_binary(0x001000, &code, true).unwrap();

    println!(
        "Initial: pc={:06X}, instruction_pc={:06X}, ir={:04X}",
        session.machine.cpu.state.pc(),
        session.machine.cpu.state.instruction_pc(),
        session.machine.cpu.state.ir()
    );
    for i in 0..8 {
        session.control().step_cck();
        println!(
            "After CCK {}: pc={:06X}, instruction_pc={:06X}, micro_step={}, pc-4={:06X}",
            i,
            session.machine.cpu.state.pc(),
            session.machine.cpu.state.instruction_pc(),
            session.machine.cpu.state.micro().micro_step,
            session.machine.cpu.state.pc().wrapping_sub(4) & 0x00FF_FFFF
        );
    }
}

#[test]
fn test_lea_step_instruction_call() {
    let mut session = DebuggerSession::new();
    let code: [u8; 8] = [
        0x41, 0xF9, 0x00, 0x00, 0x20, 0x00, // LEA ($002000).L, A0
        0x42, 0x40, // CLR.W D0
    ];
    session.load_binary(0x001000, &code, true).unwrap();
    session.control().step_instruction();
    println!(
        "After step_instruction: pc={:06X}, instruction_pc={:06X}, a0={:08X}",
        session.machine.cpu.state.pc(),
        session.machine.cpu.state.instruction_pc(),
        session.machine.cpu.state.a_long(0)
    );
}

#[test]
fn test_session_bus_access() {
    let session = DebuggerSession::new();
    let bus = session.bus();
    // In unpopulated mode with boot overlay active, offset 0..3 is synthetic boot vector (SSP = $00080000),
    // and unmapped ROM space beyond the vector table returns open bus ($FF).
    assert_eq!(bus.read_byte_debug(0x000000), 0x00);
    assert_eq!(bus.read_byte_debug(0x000001), 0x08);
    assert_eq!(bus.read_byte_debug(0x000008), 0xFF);
}

#[test]
fn test_session_temporal_step_navigation() {
    let mut session = DebuggerSession::new();
    session.control().step_backward();
    session.control().step_forward();
}

#[test]
fn test_debugger_session_controller() {
    let mut session = DebuggerSession::new();
    assert_eq!(session.studio.instructions_executed, 0);
    assert!(!session.machine.running);
    assert!(!session.studio.temporal.is_recording());
    session.studio.temporal.set_recording(true); // Enable temporal for time-travel assertions

    // Load NOPs at $001000
    let code = [0x4E, 0x71, 0x4E, 0x71, 0x4E, 0x75]; // NOP, NOP, RTS
    session.load_binary(0x001000, &code, true).unwrap();

    assert_eq!(session.machine.cpu.state.pc(), 0x001004); // Prefetch primed to 0x1004
    assert_eq!(session.machine.cpu.state.ir(), 0x4E71);

    // Step 1 instruction
    session.control().step_instruction();
    assert_eq!(session.studio.instructions_executed, 1);
    assert_eq!(session.studio.temporal.len(), 1);

    // Step CCK
    let prev_cck = session.studio.debugger.current_cck;
    session.control().step_cck();
    assert_eq!(session.studio.debugger.current_cck, prev_cck + 1);

    // Step backward (rewind)
    session.control().step_backward();
    assert_eq!(session.studio.temporal.scrub_cursor, Some(0));

    // Step forward
    session.control().step_forward();
    assert_eq!(session.studio.temporal.scrub_cursor, None); // Back to live head

    // Toggle run and execute bounded slice
    session.toggle_run();
    assert!(session.machine.running);
    let executed = session.control().run_slice(10);
    assert!(executed > 0);
    assert_eq!(session.studio.instructions_executed, 1 + executed as u64);

    // Reset cold
    session.reset();
    assert_eq!(session.studio.instructions_executed, 0);
    assert_eq!(session.studio.temporal.len(), 0);
    assert!(!session.machine.running);
}
