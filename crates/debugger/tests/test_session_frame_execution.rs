#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/binary_fixture.rs"]
mod binary_fixture;

use binary_fixture::LoadBinaryFixture;
use config::{custom_reg, A500Config, VideoStandard};
use debugger::DebuggerSession;
use machine_loop::emulator_loop::MAX_FRAME_SLICE_CCK;
use machine_loop::floppy::{FloppyDisk, FloppyInputs, Track};

fn session(standard: VideoStandard) -> DebuggerSession {
    let mut session = DebuggerSession::from_config(A500Config::standard_1mb(standard));
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();
    session
}

fn run(session: &mut DebuggerSession, studio_attached: bool, budget: usize) {
    if studio_attached {
        session.control().run_slice(budget);
    } else {
        session.machine.run_slice(budget);
    }
}

#[test]
fn studio_steps_each_clock_and_collects_the_latest_track_once() {
    let standard = VideoStandard::Pal;
    let clock_hz = standard.color_clock_hz();
    let mut start = session(standard);
    let mut tracks = vec![Track::silent(); 160];
    tracks[0] = Track::from_grid_cells(clock_hz, vec![0; 12_668]).unwrap();
    let floppy = &mut start.machine.floppy;
    floppy
        .drive_mut(0)
        .insert_disk(FloppyDisk::from_tracks(tracks).unwrap());
    for control in [0x7f, 0x77] {
        floppy.capture_inputs(FloppyInputs {
            control,
            write_enable_high: true,
            write_data_high: true,
        });
        floppy.step_cck();
    }
    for _ in 0..clock_hz.div_ceil(2) {
        floppy.step_cck();
    }
    assert!(floppy.drive(0).is_ready());
    let index = (0..=clock_hz / 5).any(|_| {
        let was_high = floppy.pins.index_high;
        floppy.step_cck();
        was_high && !floppy.pins.index_high
    });
    assert!(index);
    // Park nine CCKs after INDEX so the writes land at angles 10 and 17.
    for _ in 0..9 {
        floppy.step_cck();
    }
    floppy.rebase_cck(start.machine.cck);

    let mut direct = start.machine.clone();
    start.machine.floppy.enable_floppy_recording_observer();
    let origin = start.machine.cck;
    // Exercise both playback and an explicit paused Step CCK while letting the
    // first closed write wait for collection until the second write has closed.
    start.control().run();
    for tick in 1..=10 {
        let write = matches!(tick, 1 | 8);
        let inputs = FloppyInputs {
            control: 0x77,
            write_enable_high: !write,
            write_data_high: !write,
        };
        start.machine.floppy.capture_inputs(inputs);
        direct.floppy.capture_inputs(inputs);
        let before = start.machine.instructions;
        let retired = direct.step_cck();
        if matches!(tick, 3 | 10) {
            start.machine.stop();
            start.control().step_cck();
            assert!(!start.machine.running);
            start.control().run();
        } else {
            assert_eq!(start.control().run_slice(1), usize::from(retired));
        }
        assert!(start.machine.running);
        assert_eq!(start.machine.cck, origin + tick);
        assert_eq!(start.studio.debugger.current_cck, origin + tick);
        assert_eq!(start.machine.instructions, before + u64::from(retired));
        assert_eq!(
            start.studio.instructions_executed,
            start.machine.instructions
        );
        assert_eq!(start.machine.floppy.pins, direct.floppy.pins);
        let track = &start.machine.floppy.tracks(0).as_ref().unwrap()[0];
        assert!(track.pulse_at(10, clock_hz));
        assert_eq!(track.pulse_at(17, clock_hz), tick >= 8);
    }
    let mut collected = Vec::new();
    start.collect_changed_tracks(|change| {
        collected.push((change.drive, change.surface, change.track.clone()));
    });
    assert_eq!(
        collected,
        [(0, 0, direct.floppy.tracks(0).as_ref().unwrap()[0].clone())]
    );
    assert_eq!(collected[0].2.exceptional_positions(), [10, 17]);
    start.collect_changed_tracks(|_| panic!("already collected the changed track"));
    assert_eq!(start.machine.floppy.tracks(0), direct.floppy.tracks(0));
}

#[test]
fn frame_step_and_pause_stop_at_the_first_receiver_completion() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let mut session = session(standard);
        session.control().step_cck();
        let mut expected = session.machine.clone();
        let initial_frame = expected.memory_bus.denise.frame_builder.frame_number;
        while expected.memory_bus.denise.frame_builder.frame_number == initial_frame {
            expected.step_cck();
            assert!(expected.cck < 2 * MAX_FRAME_SLICE_CCK as u64);
        }

        session.toggle_run();
        session.control().run_slice(17);
        assert_eq!(
            session.machine.memory_bus.denise.frame_builder.frame_number,
            initial_frame
        );
        session.toggle_run();
        assert!(session.pause_pending());
        session.control().run_slice(MAX_FRAME_SLICE_CCK);
        assert!(!session.machine.running);
        assert!(!session.pause_pending());
        assert_eq!(session.machine.cck, expected.cck);
        assert_eq!(session.machine.cpu.state, expected.cpu.state);
        assert_eq!(
            session.machine.memory_bus.denise.frame_builder,
            expected.memory_bus.denise.frame_builder
        );

        // A boundary snapshot restores the actual receiver completion CCK.
        session.quick_save();
        session.control().step_cck();
        assert!(
            !session
                .machine
                .memory_bus
                .denise
                .frame_cursor
                .field_finished
        );
        session.quick_load().unwrap();
        assert!(
            session
                .machine
                .memory_bus
                .denise
                .frame_cursor
                .field_finished
        );
        assert_eq!(session.machine.cck, expected.cck);

        // Run then Pause between fields must not execute an additional field.
        session.toggle_run();
        session.toggle_run();
        assert!(!session.machine.running);
        session.control().run_slice(MAX_FRAME_SLICE_CCK);
        assert_eq!(session.machine.cck, expected.cck);

        session.control().step_frame();
        session.control().run_slice(MAX_FRAME_SLICE_CCK);
        assert!(!session.machine.running);
        assert_eq!(
            session.machine.memory_bus.denise.frame_builder.frame_number,
            initial_frame + 2
        );
    }
}

#[test]
fn game_yields_and_pauses_on_both_retiring_and_unfinished_field_ticks() {
    for standard in [VideoStandard::Pal, VideoStandard::Ntsc] {
        let start = session(standard);
        let mut receiver = start.machine.clone();
        while !receiver.memory_bus.denise.frame_cursor.field_finished {
            receiver.step_cck();
            assert!(receiver.cck <= MAX_FRAME_SLICE_CCK as u64);
        }
        let boundary = receiver.cck;
        let mut near = start;
        near.machine.step_cycles(boundary - 20);
        let mut seen = [false; 2];
        for delay in 0..16 {
            let mut initial = near.clone();
            initial.machine.step_cycles(delay);
            initial
                .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfc], true)
                .unwrap();
            let mut expected = initial.machine.clone();
            let mut count = 0;
            let retiring = loop {
                let retired = expected.step_cck();
                count += u64::from(retired);
                if expected.memory_bus.denise.frame_cursor.field_finished {
                    break retired;
                }
            };
            assert_eq!(expected.cck, boundary);
            if seen[usize::from(retiring)] {
                continue;
            }
            seen[usize::from(retiring)] = true;
            for pause in [false, true] {
                let mut actual = initial.clone();
                actual.machine.run();
                if pause {
                    actual.machine.request_pause();
                }
                assert_eq!(actual.machine.run_slice(0), 0);
                let first = actual.machine.run_slice(1);
                assert!(actual.machine.running);
                assert_eq!(actual.pause_pending(), pause);
                let rest = actual.machine.run_slice(MAX_FRAME_SLICE_CCK);
                assert_eq!((first + rest) as u64, count);
                assert_eq!(actual.machine.cck, boundary);
                assert_eq!(actual.machine.running, !pause);
                assert!(!actual.pause_pending());
                assert_eq!(actual.machine.instruction_started, !retiring);
                assert_eq!(actual.machine.instructions, count);
                assert_eq!(actual.machine.cpu.state, expected.cpu.state);
                actual.machine.request_pause();
                assert_eq!(actual.machine.run_slice(100), 0);
                assert_eq!(actual.machine.cck, boundary);
            }
            if seen == [true, true] {
                break;
            }
        }
        assert_eq!(seen, [true, true], "{standard:?} retirement phases");
    }
}

#[test]
fn guest_reset_yields_only_when_it_changes_the_starting_field_number() {
    for initial_field in [0, 1] {
        let mut initial = session(VideoStandard::Pal);
        while initial.machine.memory_bus.denise.frame_builder.frame_number < initial_field {
            initial.machine.step_cck();
            assert!(initial.machine.cck <= MAX_FRAME_SLICE_CCK as u64);
        }
        initial.machine.step_cycles(7);
        initial
            .load_binary(0x1000, &[0x4e, 0x70, 0x60, 0xfe], true)
            .unwrap();
        let start = initial.machine.cck;
        let generation = initial.machine.disk_activity_generation;
        let mut reference = initial.machine.clone();
        while reference.disk_activity_generation == generation {
            reference.step_cck();
            assert!(reference.cck - start < 100);
        }
        let reset_cck = reference.cck;
        // The starting revision asserted guest RESET at these CCKs in this PAL fixture.
        assert_eq!(reset_cck, if initial_field == 0 { 10 } else { 70_854 });
        let budget = (reset_cck - start) as usize + 1;
        if initial_field == 0 {
            reference.step_cck();
        }
        for studio in [false, true] {
            for pause in [false, true] {
                let mut actual = initial.clone();
                actual.machine.run();
                if pause {
                    actual.machine.request_pause();
                }
                run(&mut actual, studio, budget);
                assert_eq!(actual.machine.cck, reference.cck);
                assert_eq!(actual.machine.cpu.state, reference.cpu.state);
                assert_eq!(actual.machine.disk_activity_generation, generation + 1);
                assert_eq!(
                    actual.machine.memory_bus.denise.frame_builder.frame_number,
                    0
                );
                assert!(actual
                    .machine
                    .memory_bus
                    .denise
                    .frame_builder
                    .completed_field
                    .is_none());
                assert!(!actual.machine.memory_bus.denise.frame_cursor.field_finished);
                assert_eq!(actual.machine.running, initial_field == 0 || !pause);
                assert_eq!(actual.pause_pending(), initial_field == 0 && pause);
            }
        }
    }
}

#[test]
fn newly_halted_cpu_stops_on_the_same_clock_as_a_receiver_or_line_boundary() {
    let mut fault = session(VideoStandard::Pal);
    fault
        .load_binary(0x1000, &[0x30, 0x10, 0x60, 0xfe], true)
        .unwrap();
    fault.machine.cpu.state.set_a_long(0, 0x3001);
    fault.machine.cpu.state.set_ssp(0x8001);
    // Capture the real double-fault micro-step immediately before it enters HALT.
    let before_halt = loop {
        let cpu = fault.machine.cpu.clone();
        let retired = fault.machine.step_cck();
        if fault.machine.cpu.state.is_halted() {
            assert!(!retired);
            break cpu;
        }
        assert!(fault.machine.cck < 128);
    };
    for field in [false, true] {
        let mut initial = session(VideoStandard::Pal);
        let mut receiver = initial.machine.clone();
        loop {
            let end_line = receiver.memory_bus.agnus.next_cck_rolls_line();
            receiver.step_cck();
            let boundary = if field {
                receiver.memory_bus.denise.frame_cursor.field_finished
            } else {
                end_line
            };
            if boundary {
                break;
            }
            assert!(receiver.cck <= MAX_FRAME_SLICE_CCK as u64);
        }
        initial.machine.step_cycles(receiver.cck - 1);
        initial.machine.cpu = before_halt.clone();
        for studio in [false, true] {
            let mut actual = initial.clone();
            if studio && !field {
                actual.control().step_line();
            } else {
                actual.machine.run();
            }
            run(&mut actual, studio, 100);
            assert!(actual.machine.cpu.state.is_halted());
            assert!(!actual.machine.running);
            assert_eq!(actual.machine.instructions, 0);
            assert_eq!(actual.machine.cck, receiver.cck);
            assert_eq!(
                actual.machine.memory_bus.denise.frame_cursor.field_finished,
                field
            );
            actual.machine.run();
            run(&mut actual, studio, 100);
            assert_eq!(actual.machine.cck, receiver.cck);
            assert!(!actual.machine.running);
        }
    }
}

#[test]
fn partial_instruction_resumes_once_and_breakpoint_precedes_frame_completion() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfe], true)
        .unwrap();
    session.studio.temporal.set_recording(true);
    session.toggle_run();
    assert_eq!(session.control().run_slice(1), 0);
    assert_eq!(session.machine.cck, 1);
    assert_eq!(session.studio.debugger.trace.len(), 0);
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x1002);
    session.control().request_pause();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1002);
    assert_eq!(session.studio.instructions_executed, 1);
    assert_eq!(session.studio.debugger.trace.len(), 0);
    assert_eq!(session.studio.temporal.len(), 0);
    assert_eq!(
        session.machine.memory_bus.denise.frame_builder.frame_number,
        0
    );

    session.control().step_frame();
    let cck = session.machine.cck;
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(session.machine.cck, cck);
}

#[test]
fn cpu_stop_allows_frame_steps_but_halt_and_reset_cancel_them() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x72, 0x27, 0x00], true)
        .unwrap();
    session.control().step_frame();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(session.machine.cpu.state.is_stopped());
    assert!(!session.machine.running);
    assert!(!session.pause_pending());
    assert_eq!(
        session.machine.memory_bus.denise.frame_builder.frame_number,
        1
    );
    assert_eq!(session.studio.debugger.trace.len(), 1);
    session.machine.cpu.state.set_halted(true);
    let cck = session.machine.cck;
    session.control().step_frame();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert!(!session.pause_pending());
    assert_eq!(session.machine.cck, cck);
    session.control().step_frame();
    session.reset();
    assert!(!session.machine.running);
    assert!(!session.pause_pending());
}

#[test]
fn game_mode_bypasses_inspection_and_breakpoints_without_changing_emulation() {
    let mut session = session(VideoStandard::Pal);
    // ADDQ.L #1,D0; MOVE.L D0,$2000; BRA.S $1000.
    session
        .load_binary(
            0x1000,
            &[0x52, 0x80, 0x23, 0xc0, 0, 0, 0x20, 0, 0x60, 0xf6],
            true,
        )
        .unwrap();
    session.studio.temporal.set_recording(true);
    for _ in 0..3 {
        session.control().step_instruction();
    }
    let live_cpu = session.machine.cpu.state.clone();
    assert_eq!(live_cpu.d_long(0), 1);
    session.control().scrub_to_frame(0);
    assert_eq!(session.machine.cpu.state.d_long(0), 0);
    let trace = session.studio.debugger.trace.entries();
    let history = session.studio.temporal.len();
    let instructions = session.studio.instructions_executed;
    let debugger_cck = session.studio.debugger.current_cck;
    let diff = session.studio.prev_hex_bytes;
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x1000);
    session.control().detach();
    assert_eq!(session.machine.cpu.state, live_cpu);
    assert!(session.studio.temporal.scrub_cursor.is_none());
    let mut expected = session.machine.clone();
    let initial_frame = expected.memory_bus.denise.frame_builder.frame_number;
    let mut game_retirements = 0;
    while expected.memory_bus.denise.frame_builder.frame_number == initial_frame {
        game_retirements += u64::from(expected.step_cck());
    }
    session.machine.run();
    session.machine.run_slice(MAX_FRAME_SLICE_CCK);
    assert!(session.machine.running);
    assert_eq!(session.save_state(), expected.save_state());
    assert_eq!(session.studio.debugger.trace.entries(), trace);
    assert_eq!(session.studio.temporal.len(), history);
    assert_eq!(session.studio.instructions_executed, instructions);
    assert_eq!(session.studio.debugger.current_cck, debugger_cck);
    assert_eq!(session.studio.prev_hex_bytes, diff);
    assert!(session.studio.prev_cpu_state.is_none());
    session.machine.request_pause();
    assert!(!session.machine.running);
    session.control().synchronize_inspection();
    assert_eq!(
        session.studio.instructions_executed,
        instructions + game_retirements
    );
    session.toggle_run();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(
        !session.machine.running,
        "breakpoints reconnect on returning to Debug"
    );
    assert_eq!(session.studio.debugger.current_cck, session.machine.cck);
    assert!(session.studio.temporal.is_recording());
}

#[test]
fn cpu_stop_keeps_chip_clocks_running_until_user_pauses_at_a_field_boundary() {
    for studio_attached in [true, false] {
        let mut session = session(VideoStandard::Ntsc);
        session
            .load_binary(0x1000, &[0x4e, 0x72, 0x27, 0x00], true)
            .unwrap();
        session.studio.temporal.set_recording(true);
        session
            .studio
            .debugger
            .breakpoints
            .add_pc_breakpoint(0x1004);
        session.machine.run();
        run(&mut session, studio_attached, 30);
        assert!(session.machine.cpu.state.is_stopped());
        assert!(session.machine.running);
        assert_eq!(session.machine.cck, 30);
        session.machine.request_pause();
        run(&mut session, studio_attached, MAX_FRAME_SLICE_CCK);
        assert!(!session.machine.running);
        assert_eq!(
            session.machine.memory_bus.denise.frame_builder.frame_number,
            1
        );
        assert!(session.machine.cpu.state.is_stopped());

        // Run must also resume the machine when its CPU was already stopped.
        session.machine.run();
        run(&mut session, studio_attached, MAX_FRAME_SLICE_CCK);
        assert!(session.machine.running);
        assert_eq!(
            session.machine.memory_bus.denise.frame_builder.frame_number,
            2
        );
        assert!(session.machine.cpu.state.is_stopped());
        assert_eq!(session.studio.debugger.trace.len(), 0);
        assert_eq!(session.studio.temporal.len(), 0);
        assert_eq!(session.machine.instructions, 1);
        assert_eq!(
            session.studio.instructions_executed,
            u64::from(studio_attached)
        );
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
    session
        .machine
        .memory_bus
        .write_custom_word(custom_reg::paula::REGISTER_INTENA, 0xc008);
    session.machine.memory_bus.cia_a.set_talo(40);
    session.machine.memory_bus.cia_a.set_tahi(0);
    session.machine.memory_bus.cia_a.set_icr(0x81);
    session.machine.memory_bus.cia_a.set_cra(0x09);
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x1004);
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x2000);
    session.toggle_run();
    session.control().run_slice(30);
    assert!(session.machine.running);
    assert!(session.machine.cpu.state.is_stopped());
    assert_eq!(session.studio.debugger.trace.len(), 0);

    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert!(!session.machine.cpu.state.is_stopped());
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x2000);
    assert_eq!(session.machine.cpu.state.d_long(0), 0);
    assert_eq!(session.studio.debugger.trace.len(), 0);
    assert_ne!(
        session.machine.memory_bus.paula.interrupts.intreq & 0x0008,
        0
    );

    session
        .studio
        .debugger
        .breakpoints
        .remove_pc_breakpoint(0x2000);
    session.toggle_run();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1004);
    assert_eq!(session.machine.cpu.state.d_long(0), 0);
    let program_counters: Vec<_> = session
        .studio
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
    session.control().step_instruction();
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
    session.studio.temporal.set_recording(true);
    session.studio.prev_hex_base = 0x2000;
    session.control().step_instruction();
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x1002);
    session.studio.debugger.breakpoints.pc_breakpoints[0].enabled = false;
    session
        .studio
        .debugger
        .breakpoints
        .add_conditional_breakpoint(0x1000, BreakpointCondition::eq(ConditionRegister::D(0), 3));
    let trace = session.studio.debugger.trace.entries();
    let history = session.studio.temporal.len();
    let diff = session.studio.prev_hex_bytes;
    session.toggle_run();
    session.control().run_slice(1);
    assert!(session.machine.running);
    assert_eq!(session.studio.prev_hex_bytes, diff);
    assert_eq!(session.studio.debugger.trace.entries(), trace);
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(session.machine.cpu.state.instruction_pc(), 0x1000);
    assert_eq!(session.machine.cpu.state.d_long(0), 3);
    assert_eq!(
        session.machine.memory_bus.read_storage_word_debug(0x2000),
        0
    );
    assert_eq!(
        session.machine.memory_bus.read_storage_word_debug(0x2002),
        3
    );
    assert_eq!(session.studio.debugger.trace.entries(), trace);
    assert_eq!(session.studio.temporal.len(), history);
    assert_eq!(session.studio.debugger.current_cck, session.machine.cck);
    assert_eq!(
        session.studio.prev_cpu_state.as_ref(),
        Some(&session.machine.cpu.state)
    );
    let cck = session.machine.cck;
    session.toggle_run();
    assert_eq!(session.control().run_slice(MAX_FRAME_SLICE_CCK), 0);
    assert_eq!(
        session.machine.cck, cck,
        "immediate breakpoint executes nothing"
    );
    session.control().step_instruction();
    assert_eq!(session.machine.cpu.state.d_long(0), 4);
    assert_eq!(session.studio.prev_cpu_state.as_ref().unwrap().d_long(0), 3);
    assert_eq!(session.studio.debugger.trace.len(), trace.len() + 1);
    assert_eq!(session.studio.temporal.len(), history + 1);
}

#[test]
fn returning_from_game_defers_breakpoints_and_inspection_until_pause_completes() {
    let mut session = session(VideoStandard::Pal);
    session.control().detach();
    session.studio.temporal.set_recording(true);
    session
        .studio
        .debugger
        .breakpoints
        .add_pc_breakpoint(0x1000);
    session.machine.run();
    session.machine.run_slice(1);
    session.machine.request_pause();
    session.machine.run_slice(17);
    assert!(session.pause_pending());
    assert!(session.studio.prev_cpu_state.is_none());
    assert!(session.studio.debugger.trace.entries().is_empty());
    assert!(session.studio.temporal.is_empty());
    session.machine.run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(
        session.machine.memory_bus.denise.frame_builder.frame_number,
        1
    );
    assert_eq!(session.studio.debugger.current_cck, 0);
    session.control().synchronize_inspection();
    assert_eq!(session.studio.debugger.current_cck, session.machine.cck);
    assert!(
        session.studio.instructions_executed > 0,
        "retired total includes the Game interval"
    );
    session.toggle_run();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert_eq!(
        session.machine.memory_bus.denise.frame_builder.frame_number,
        1
    );
}

#[test]
fn explicit_step_after_an_unrecorded_partial_instruction_starts_diagnostics() {
    let mut session = session(VideoStandard::Pal);
    session
        .load_binary(0x1000, &[0x4e, 0x71, 0x60, 0xfe], true)
        .unwrap();
    session.studio.temporal.set_recording(true);
    session.toggle_run();
    session.control().run_slice(1);
    session.control().request_pause();
    session.control().run_slice(MAX_FRAME_SLICE_CCK);
    assert!(!session.machine.running);
    assert!(session.studio.debugger.trace.entries().is_empty());
    let cck = session.machine.cck;
    session.control().step_cck();
    assert_eq!(session.studio.debugger.trace.len(), 1);
    assert_eq!(session.studio.temporal.len(), 1);
    assert_eq!(session.studio.debugger.trace.get(0).unwrap().cck, cck);
    session.control().step_instruction();
    assert_eq!(
        session.studio.debugger.trace.len(),
        1,
        "continuation is recorded once"
    );
}
#[test]
fn keyboard_warm_reset_ends_the_slice_at_the_new_timeline() {
    for explicit in [false, true] {
        let mut session = session(VideoStandard::Pal);
        session.machine.run();
        session.machine.run_slice(1000);
        let previous = session.machine.disk_activity_generation;
        for code in [0x63, 0x66, 0x67] {
            session.machine.keyboard.key_down(code);
        }
        if explicit {
            session.control().step_frame();
        }
        run(&mut session, explicit, 100);
        assert_eq!(session.machine.cck, 0);
        assert_eq!(session.machine.disk_activity_generation, previous + 1);
        assert_eq!(session.machine.running, !explicit);
        assert!(!session.machine.instruction_started);
        assert!(!session.studio.stepping());
    }
}

#[test]
fn keyboard_reset_during_step_instruction_discards_the_partial_instruction() {
    let mut studio = session(VideoStandard::Pal);
    studio
        .load_binary(0x1000, &[0x80, 0xfc, 0, 3, 0x4e, 0x71], true)
        .unwrap();
    studio.machine.cpu.state.set_d_long(0, 0x1234);
    for _ in 0..32 {
        studio.control().step_cck();
        if studio.machine.cpu.state.micro().clocks_remaining > 4 {
            break;
        }
    }
    assert!(studio.machine.cpu.state.micro().clocks_remaining > 4);
    assert!(studio.machine.instruction_started);
    assert_eq!(studio.machine.instructions, 0);
    let generation = studio.machine.disk_activity_generation;
    let trace_len = studio.studio.debugger.trace.len();
    for code in [0x63, 0x66, 0x67] {
        studio.machine.keyboard.key_down(code);
    }
    studio.control().step_instruction();
    assert_eq!(studio.machine.cck, 0);
    assert_eq!(studio.machine.disk_activity_generation, generation + 1);
    assert!(!studio.machine.instruction_started);
    assert!(!studio.machine.running);
    assert_eq!(studio.machine.instructions, 0);
    assert_eq!(studio.studio.instructions_executed, 0);
    assert_eq!(studio.studio.debugger.trace.len(), trace_len);
    let restart_pc = studio.machine.cpu.state.instruction_pc();
    studio.control().step_cck();
    let trace = studio.studio.debugger.trace.entries();
    assert_eq!(trace.len(), trace_len + 1);
    assert_eq!((trace[trace_len].cck, trace[trace_len].pc), (0, restart_pc));
}

#[test]
fn line_step_stops_at_exact_pal_and_alternating_ntsc_boundaries() {
    for (standard, lengths) in [
        (VideoStandard::Pal, [227, 227, 227]),
        (VideoStandard::Ntsc, [227, 228, 227]),
    ] {
        let mut studio = session(standard);
        studio.machine.step_cycles(13);
        studio.studio.temporal.set_recording(true);
        let mut boundary = 0;
        for (index, length) in lengths.into_iter().enumerate() {
            boundary += length;
            studio.control().step_line();
            while studio.machine.running {
                studio.control().run_slice(19);
                assert!(studio.machine.cck <= boundary);
            }
            assert_eq!(studio.machine.cck, boundary);
            assert_eq!(studio.machine.memory_bus.agnus.hpos, 0);
            assert_eq!(studio.machine.memory_bus.agnus.vpos, index as u16 + 1);
            assert_eq!(studio.studio.debugger.current_cck, boundary);
        }
        assert!(!studio.studio.debugger.trace.is_empty());
        assert!(!studio.studio.temporal.is_empty());
    }
}

#[test]
fn vertical_write_does_not_finish_line_step_and_breakpoint_or_halt_can() {
    let mut studio = session(VideoStandard::Pal);
    studio.machine.step_cycles(13);
    assert!(studio
        .machine
        .memory_bus
        .write_custom_word(custom_reg::agnus::REGISTER_VPOSW, 1));
    studio.control().step_line();
    studio.control().run_slice(19);
    assert_eq!(studio.machine.memory_bus.agnus.vpos, 256);
    assert!(studio.machine.running);
    studio.control().run_slice(227);
    assert_eq!(studio.machine.cck, 227);
    assert_eq!(studio.machine.memory_bus.agnus.vpos, 257);
    assert!(!studio.machine.running);

    let mut studio = session(VideoStandard::Pal);
    studio.studio.debugger.breakpoints.add_pc_breakpoint(0x1000);
    studio.control().step_line();
    assert_eq!(studio.control().run_slice(227), 0);
    assert_eq!(studio.machine.cck, 0);
    assert!(!studio.machine.running);
    studio
        .studio
        .debugger
        .breakpoints
        .remove_pc_breakpoint(0x1000);
    studio.machine.cpu.state.set_halted(true);
    studio.control().step_line();
    assert_eq!(studio.control().run_slice(227), 0);
    assert_eq!(studio.machine.cck, 0);
    assert!(!studio.machine.running);
}

#[test]
fn step_cck_spends_two_cpu_clocks_inside_a_divide_then_instruction_step_finishes_it() {
    let mut studio = session(VideoStandard::Pal);
    // DIVU.W #3,D0; NOP.
    studio
        .load_binary(0x1000, &[0x80, 0xfc, 0, 3, 0x4e, 0x71], true)
        .unwrap();
    studio.machine.cpu.state.set_d_long(0, 0x1234);
    for _ in 0..32 {
        if studio.machine.cpu.state.micro().clocks_remaining > 4 {
            break;
        }
        studio.control().step_cck();
    }
    let previous = studio.machine.cpu.state.micro().clocks_remaining;
    let cck = studio.machine.cck;
    assert!(previous > 4, "The guest must reach DIVU's internal clocks");
    assert_eq!(studio.machine.cpu.state.instruction_pc(), 0x1000);
    assert_eq!(studio.machine.instructions, 0);
    studio.studio.debugger.breakpoints.add_pc_breakpoint(0x1000);
    studio.control().step_cck();
    assert_eq!(studio.machine.cck, cck + 1);
    assert_eq!(studio.machine.cpu.state.instruction_pc(), 0x1000);
    assert_eq!(
        studio.machine.cpu.state.micro().clocks_remaining,
        previous - 2
    );
    assert_eq!(studio.machine.instructions, 0);
    studio.control().step_instruction();
    assert_eq!(studio.machine.cpu.state.instruction_pc(), 0x1004);
    assert_eq!(studio.machine.cpu.state.d_long(0), 0x0001_0611);
    assert_eq!(studio.machine.instructions, 1);
}
