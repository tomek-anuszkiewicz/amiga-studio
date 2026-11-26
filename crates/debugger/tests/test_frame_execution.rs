#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use config::{custom_reg, A500Config, VideoStandard};
use debugger::{session::MAX_FRAME_SLICE_CCK, DebuggerSession};

fn session(standard: VideoStandard) -> DebuggerSession {
    let mut session = DebuggerSession::from_config(A500Config::standard_1mb(standard));
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session
}

#[test]
fn frame_step_and_pause_stop_at_the_first_receiver_completion() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut session = session(standard);
        session.step_cck();
        let mut expected = session.machine.clone();
        let initial_frame = expected.denise.frame_builder.frame_number;
        while expected.denise.frame_builder.frame_number == initial_frame {
            expected.step_cck();
            assert!(expected.cck < 2 * MAX_FRAME_SLICE_CCK as u64);
        }

        session.toggle_run();
        session.run_frame_slice(17);
        assert_eq!(
            session.machine.denise.frame_builder.frame_number,
            initial_frame
        );
        session.toggle_run();
        assert!(session.pause_pending());
        session.run_frame_slice(MAX_FRAME_SLICE_CCK);
        assert!(!session.is_running);
        assert!(!session.pause_pending());
        assert_eq!(session.machine.cck, expected.cck);
        assert_eq!(session.machine.cpu.state, expected.cpu.state);
        assert_eq!(
            session.machine.denise.frame_builder,
            expected.denise.frame_builder
        );

        // A boundary snapshot restores the actual receiver completion CCK.
        session.quick_save();
        session.step_cck();
        assert!(!session.at_frame_boundary());
        session.quick_load().unwrap();
        assert!(session.at_frame_boundary());
        assert_eq!(session.machine.cck, expected.cck);

        // Run then Pause between fields must not execute an additional field.
        session.toggle_run();
        session.toggle_run();
        assert!(!session.is_running);
        session.run_frame_slice(MAX_FRAME_SLICE_CCK);
        assert_eq!(session.machine.cck, expected.cck);

        session.step_frame();
        session.run_frame_slice(MAX_FRAME_SLICE_CCK);
        assert!(!session.is_running);
        assert_eq!(
            session.machine.denise.frame_builder.frame_number,
            initial_frame + 2
        );
    }
}

#[test]
fn partial_instruction_resumes_once_and_breakpoint_precedes_frame_completion() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfe], true)
        .unwrap();
    session.temporal.set_recording(true);
    session.toggle_run();
    assert_eq!(session.run_frame_slice(1), 0);
    assert_eq!(session.machine.cck, 1);
    assert_eq!(session.debugger.trace.len(), 0);
    session.debugger.breakpoints.add_pc_breakpoint(0x1002);
    session.request_pause();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1002);
    assert_eq!(session.instructions_executed, 1);
    assert_eq!(session.debugger.trace.len(), 0);
    assert_eq!(session.temporal.len(), 0);
    assert_eq!(session.machine.denise.frame_builder.frame_number, 0);

    session.step_frame();
    let cck = session.machine.cck;
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.cck, cck);
}

#[test]
fn cpu_stop_allows_frame_steps_but_halt_and_reset_cancel_them() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x72, 0x27, 0x00], true)
        .unwrap();
    session.step_frame();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(session.machine.cpu.state.is_stopped());
    assert!(!session.is_running);
    assert!(!session.pause_pending());
    assert_eq!(session.machine.denise.frame_builder.frame_number, 1);
    assert_eq!(session.debugger.trace.len(), 1);
    session.machine.cpu.state.set_halted(true);
    let cck = session.machine.cck;
    session.step_frame();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert!(!session.pause_pending());
    assert_eq!(session.machine.cck, cck);
    session.step_frame();
    session.reset();
    assert!(!session.is_running);
    assert!(!session.pause_pending());
}

#[test]
fn game_mode_bypasses_inspection_and_breakpoints_without_changing_emulation() {
    let mut session = session(VideoStandard::Pal);
    session.temporal.set_recording(true);
    session.step_instruction();
    let trace = session.debugger.trace.entries();
    let history = session.temporal.len();
    let instructions = session.instructions_executed;
    let debugger_cck = session.debugger.current_cck;
    let diff = session.prev_hex_bytes;
    session.debugger.breakpoints.add_pc_breakpoint(0x1000);
    session.set_debugger_enabled(false);
    let mut expected = session.machine.clone();
    let initial_frame = expected.denise.frame_builder.frame_number;
    while expected.denise.frame_builder.frame_number == initial_frame {
        expected.step_cck();
    }
    session.toggle_run();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(session.is_running);
    assert_eq!(session.save_state(), expected.save_state());
    assert_eq!(session.debugger.trace.entries(), trace);
    assert_eq!(session.temporal.len(), history);
    assert_eq!(session.instructions_executed, instructions);
    assert_eq!(session.debugger.current_cck, debugger_cck);
    assert_eq!(session.prev_hex_bytes, diff);
    assert!(session.prev_cpu_state.is_none());
    session.request_pause();
    assert!(!session.is_running);
    session.set_debugger_enabled(true);
    session.toggle_run();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(
        !session.is_running,
        "breakpoints reconnect on returning to Debug"
    );
    assert_eq!(session.debugger.current_cck, session.machine.cck);
    assert!(session.temporal.is_recording());
}

#[test]
fn cpu_stop_keeps_chip_clocks_running_until_user_pauses_at_a_field_boundary() {
    for debugger_enabled in [true, false] {
        let mut session = session(VideoStandard::Ntsc);
        session
            .load_binary(0x1000, &[0x4e, 0x72, 0x27, 0x00], true)
            .unwrap();
        session.set_debugger_enabled(debugger_enabled);
        session.temporal.set_recording(true);
        session.debugger.breakpoints.add_pc_breakpoint(0x1004);
        session.toggle_run();
        session.run_frame_slice(30);
        assert!(session.machine.cpu.state.is_stopped());
        assert!(session.is_running);
        assert_eq!(session.machine.cck, 30);
        session.request_pause();
        session.run_frame_slice(MAX_FRAME_SLICE_CCK);
        assert!(!session.is_running);
        assert_eq!(session.machine.denise.frame_builder.frame_number, 1);
        assert!(session.machine.cpu.state.is_stopped());

        // Run must also resume the machine when its CPU was already stopped.
        session.toggle_run();
        session.run_frame_slice(MAX_FRAME_SLICE_CCK);
        assert!(session.is_running);
        assert_eq!(session.machine.denise.frame_builder.frame_number, 2);
        assert!(session.machine.cpu.state.is_stopped());
        assert_eq!(session.debugger.trace.len(), 0);
        assert_eq!(session.temporal.len(), 0);
        assert_eq!(session.instructions_executed, u64::from(debugger_enabled));
    }
}

#[test]
fn stopped_cpu_wakes_from_cia_timer_and_breakpoints_resume_with_execution() {
    let mut session = session(VideoStandard::Pal);
    // STOP #$2000; MOVEQ #42,D0; BRA.S *.
    session
        .load_binary(
            0x1000,
            &[0x4e, 0x72, 0x20, 0x00, 0x70, 0x2a, 0x60, 0xfe],
            true,
        )
        .unwrap();
    session
        .load_binary(0x68, &[0x00, 0x00, 0x20, 0x00], false)
        .unwrap();
    // Read CIA-A ICR, clear Paula PORTS, then RTE to the instruction after STOP.
    session
        .load_binary(
            0x2000,
            &[
                0x12, 0x39, 0x00, 0xbf, 0xed, 0x01, 0x33, 0xfc, 0x00, 0x08, 0x00, 0xdf, 0xf0, 0x9c,
                0x4e, 0x73,
            ],
            false,
        )
        .unwrap();
    session.machine.memory_bus().write_custom_word(
        custom_reg::paula::REGISTER_INTENA,
        0xc008,
        "CPU",
    );
    session.machine.cia_a.set_talo(40);
    session.machine.cia_a.set_tahi(0);
    session.machine.cia_a.set_icr(0x81);
    session.machine.cia_a.set_cra(0x09);
    session.debugger.breakpoints.add_pc_breakpoint(0x1004);
    session.debugger.breakpoints.add_pc_breakpoint(0x2000);
    session.toggle_run();
    session.run_frame_slice(30);
    assert!(session.is_running);
    assert!(session.machine.cpu.state.is_stopped());
    assert_eq!(session.debugger.trace.len(), 0);

    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert!(!session.machine.cpu.state.is_stopped());
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x2000);
    assert_eq!(session.machine.cpu.state.d_long(0), 0);
    assert_eq!(session.debugger.trace.len(), 0);
    assert_ne!(session.machine.paula.interrupts.intreq & 0x0008, 0);

    session.debugger.breakpoints.remove_pc_breakpoint(0x2000);
    session.toggle_run();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1004);
    assert_eq!(session.machine.cpu.state.d_long(0), 0);
    let program_counters: Vec<_> = session
        .debugger
        .trace
        .entries()
        .iter()
        .map(|entry| entry.pc)
        .collect();
    assert!(
        program_counters.is_empty(),
        "continuous Run does not record the interrupt handler"
    );
    session.step_instruction();
    assert_eq!(session.machine.cpu.state.d_long(0), 42);
}

#[test]
fn continuous_run_checks_live_conditions_without_collecting_diagnostics() {
    use debugger::{BreakpointCondition, ConditionRegister};
    let mut session = session(VideoStandard::Pal);
    // ADDQ.L #1,D0; MOVE.L D0,$2000; BRA.S $1000.
    session
        .load_binary(
            0x1000,
            &[0x52, 0x80, 0x23, 0xc0, 0, 0, 0x20, 0, 0x60, 0xf6],
            true,
        )
        .unwrap();
    session.temporal.set_recording(true);
    session.prev_hex_base = 0x2000;
    session.step_instruction();
    session.debugger.breakpoints.add_pc_breakpoint(0x1002);
    session.debugger.breakpoints.pc_breakpoints[0].enabled = false;
    session
        .debugger
        .breakpoints
        .add_conditional_breakpoint(0x1000, BreakpointCondition::eq(ConditionRegister::D(0), 3));
    let trace = session.debugger.trace.entries();
    let history = session.temporal.len();
    let diff = session.prev_hex_bytes;
    session.toggle_run();
    session.run_frame_slice(1);
    assert!(session.is_running);
    assert_eq!(session.prev_hex_bytes, diff);
    assert_eq!(session.debugger.trace.entries(), trace);
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1000);
    assert_eq!(session.machine.cpu.state.d_long(0), 3);
    assert_eq!(session.bus().read_word_debug(0x2000), 0);
    assert_eq!(session.bus().read_word_debug(0x2002), 3);
    assert_eq!(session.debugger.trace.entries(), trace);
    assert_eq!(session.temporal.len(), history);
    assert_eq!(session.debugger.current_cck, session.machine.cck);
    assert_eq!(
        session.prev_cpu_state.as_ref(),
        Some(&session.machine.cpu.state)
    );
    let cck = session.machine.cck;
    session.toggle_run();
    assert_eq!(session.run_frame_slice(MAX_FRAME_SLICE_CCK), 0);
    assert_eq!(
        session.machine.cck, cck,
        "immediate breakpoint executes nothing"
    );
    session.step_instruction();
    assert_eq!(session.machine.cpu.state.d_long(0), 4);
    assert_eq!(session.prev_cpu_state.as_ref().unwrap().d_long(0), 3);
    assert_eq!(session.debugger.trace.len(), trace.len() + 1);
    assert_eq!(session.temporal.len(), history + 1);
}

#[test]
fn returning_from_game_defers_breakpoints_and_inspection_until_pause_completes() {
    let mut session = session(VideoStandard::Pal);
    session.set_debugger_enabled(false);
    session.temporal.set_recording(true);
    session.debugger.breakpoints.add_pc_breakpoint(0x1000);
    session.toggle_run();
    session.run_frame_slice(1);
    session.request_pause();
    session.set_debugger_enabled(true);
    session.run_frame_slice(17);
    assert!(session.pause_pending());
    assert!(session.prev_cpu_state.is_none());
    assert!(session.debugger.trace.entries().is_empty());
    assert!(session.temporal.is_empty());
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.denise.frame_builder.frame_number, 1);
    assert_eq!(session.debugger.current_cck, session.machine.cck);
    assert!(
        session.instructions_executed > 0,
        "retired total includes the Game interval"
    );
    session.toggle_run();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert_eq!(session.machine.denise.frame_builder.frame_number, 1);
}

#[test]
fn explicit_step_after_an_unrecorded_partial_instruction_starts_diagnostics() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfe], true)
        .unwrap();
    session.temporal.set_recording(true);
    session.toggle_run();
    session.run_frame_slice(1);
    session.request_pause();
    session.run_frame_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.is_running);
    assert!(session.debugger.trace.entries().is_empty());
    let cck = session.machine.cck;
    session.step_cck();
    assert_eq!(session.debugger.trace.len(), 1);
    assert_eq!(session.temporal.len(), 1);
    assert_eq!(session.debugger.trace.get(0).unwrap().cck, cck);
    session.step_instruction();
    assert_eq!(
        session.debugger.trace.len(),
        1,
        "continuation is recorded once"
    );
}
#[test]
fn keyboard_warm_reset_ends_the_slice_at_the_new_timeline() {
    let mut session = debugger::DebuggerSession::new();
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session.set_debugger_enabled(false);
    session.toggle_run();
    session.run_frame_slice(1000);
    for code in [0x63, 0x66, 0x67] {
        session.machine.keyboard.key_down(code);
    }
    session.run_frame_slice(100);
    assert_eq!(session.machine.cck, 0);
    assert!(session.is_running);
}
