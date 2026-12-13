#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui_kittest::kittest::NodeT;
use egui_kittest::{
    kittest::{by, Queryable},
    Harness,
};
use exchange::commands::{
    FrontendEvent, HistoryCommand, HostCommand, HostObservation, HostReply, HostStatus, HostValue,
    StudioCommand, StudioValue,
};
use exchange::host_runtime::ExecutionGate;
use exchange::inspection::BreakpointManager;
use exchange::test_support::NativeFixture;
use exchange::{Frontend, Lifecycle, Startup, Wake};
use gui::{EmulatorApp, ViewMode};
use std::time::{Duration, Instant};

struct ViewQueue {
    frontend: Frontend,
    _worker: Lifecycle,
    next_request: u64,
}

impl ViewQueue {
    fn start(startup: Startup) -> (Self, HostStatus) {
        let (frontend, worker_ends) = exchange::queues(Wake::new(|_| {}));
        let worker = exchange::start(worker_ends, startup).unwrap();
        let mut exchange = Self {
            frontend,
            _worker: worker,
            next_request: 1,
        };
        let status = exchange.wait_for_status(|_| true);
        (exchange, status)
    }

    fn wait<T>(&mut self, mut select: impl FnMut(FrontendEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            while let Some(event) = self.frontend.events.try_recv().unwrap() {
                if let Some(result) = select(event) {
                    return result;
                }
            }
            assert!(
                Instant::now() < deadline,
                "Expected owner event never arrived"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_for_status(&mut self, ready: impl Fn(HostStatus) -> bool) -> HostStatus {
        self.wait(|event| match event {
            FrontendEvent::StatusChanged(status) if ready(status) => Some(status),
            _ => None,
        })
    }

    fn command(&mut self, status: HostStatus, mut command: HostCommand) -> HostReply {
        let id = self.next_request;
        self.next_request += 1;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match self.frontend.commands.try_send(status.request(id, command)) {
                Ok(()) => break,
                Err(busy) => command = busy.0,
            }
            assert!(Instant::now() < deadline, "Owner command was not admitted");
            std::thread::yield_now();
        }
        self.wait(|event| match event {
            FrontendEvent::Reply(reply) if reply.id == id => Some(reply),
            _ => None,
        })
    }
}

fn game_startup() -> Startup {
    let mut startup = Startup::default()
        .with_native_fixture(NativeFixture::default().program(0x1000, &[0x60, 0xfe]));
    startup.view = ViewMode::ScreenOnly;
    startup
}

#[test]
fn cold_game_rejects_studio_commands_and_preserves_machine_until_acknowledged() {
    let gate = ExecutionGate::closed();
    let mut startup = game_startup();
    startup.execution_gate = Some(gate.clone());
    let (mut owner, game) = ViewQueue::start(startup);
    let rejected = owner.command(game, HostCommand::Studio(StudioCommand::Inspect));
    assert!(rejected.value.is_err());
    assert_eq!(rejected.status, game);
    let rejected = owner.command(game, HostCommand::Studio(StudioCommand::StepCck));
    assert!(rejected.value.is_err());
    assert_eq!(rejected.status.cck, 0);
    let redundant = owner.command(game, HostCommand::SwitchView(ViewMode::ScreenOnly));
    assert_eq!(redundant.status.view_epoch, game.view_epoch);

    let reply = owner.command(game, HostCommand::Run);
    reply.value.unwrap();
    let started = reply.status;
    assert!(started.running);
    assert_eq!(started.cck, game.cck);
    assert_eq!(started.field_number, 0);
    let pending = owner.command(started, HostCommand::SwitchView(ViewMode::Developer));
    assert!(pending.value.is_ok());
    assert!(pending.status.switch_pending);
    assert!(pending.status.running && pending.status.pause_pending);
    assert!(!pending.status.gameplay_enabled());
    assert_eq!(pending.status.view, ViewMode::ScreenOnly);
    assert_eq!(pending.status.view_epoch, game.view_epoch);
    let rejected = owner.command(started, HostCommand::Studio(StudioCommand::StepInstruction));
    assert!(rejected.value.is_err());
    assert_eq!(rejected.status.cck, started.cck);

    gate.open();
    let studio = owner
        .wait_for_status(|status| !status.switch_pending && status.view == ViewMode::Developer);
    assert!(studio.cck > started.cck);
    assert_eq!(studio.view, ViewMode::Developer);
    assert_eq!(studio.generation, game.generation);
    assert_eq!(studio.view_epoch, game.view_epoch + 1);
    assert_eq!(studio.field_number, 1);
    assert!(!studio.running);
    let reply = owner.command(studio, HostCommand::Studio(StudioCommand::Inspect));
    let Ok(HostValue::Studio(StudioValue::Inspection(data))) = reply.value else {
        panic!("Missing acknowledged Studio inspection");
    };
    assert_eq!(data.cck, studio.cck);
    assert!(data.trace.is_empty());
    assert!(data.temporal.is_empty());
    assert_eq!(data.previous_cpu.as_ref(), Some(&data.cpu));
    assert!(data.instructions_executed > 0);
    assert!(!studio.has_quicksave);

    let game = owner
        .command(studio, HostCommand::SwitchView(ViewMode::ScreenOnly))
        .status;
    let studio_again = owner
        .command(game, HostCommand::SwitchView(ViewMode::Developer))
        .status;
    assert_eq!(studio_again.view_epoch, studio.view_epoch + 2);
    assert!(!studio_again.running);
    let before = owner.command(
        studio_again,
        HostCommand::Observe(HostObservation::MachineState),
    );
    for command in [
        HostCommand::Studio(StudioCommand::StepCck),
        HostCommand::Studio(StudioCommand::History(HistoryCommand::ToggleRecording)),
        HostCommand::Studio(StudioCommand::Inspect),
    ] {
        let stale = owner.command(studio, command);
        assert!(stale.value.is_err());
        assert_eq!(stale.status, studio_again);
    }
    let after = owner.command(
        studio_again,
        HostCommand::Observe(HostObservation::MachineState),
    );
    let (Ok(HostValue::MachineState(before)), Ok(HostValue::MachineState(after))) =
        (before.value, after.value)
    else {
        panic!("Missing machine observations");
    };
    assert_eq!(after, before);
}

#[test]
fn leaving_historical_inspection_restores_the_live_cpu_and_retains_history() {
    // MOVEQ #1,D0; MOVEQ #2,D0; BRA.S *
    let (mut owner, mut status) = ViewQueue::start(Startup::default().with_native_fixture(
        NativeFixture::default().program(0x1000, &[0x70, 1, 0x70, 2, 0x60, 0xfe]),
    ));
    let mut execute = |command| {
        let reply = owner.command(status, command);
        status = reply.status;
        (reply.status, reply.value.unwrap())
    };
    execute(HostCommand::Studio(StudioCommand::History(
        HistoryCommand::ToggleRecording,
    )));
    execute(HostCommand::Studio(StudioCommand::StepInstruction));
    execute(HostCommand::Studio(StudioCommand::StepInstruction));
    let (live, HostValue::Studio(StudioValue::Inspection(live_data))) =
        execute(HostCommand::Studio(StudioCommand::Inspect))
    else {
        panic!("Missing live Studio inspection");
    };
    assert_eq!(live_data.cpu.d_long(0), 2);
    assert_eq!(live_data.temporal.len(), 2);
    let (_, HostValue::MachineState(live_machine)) =
        execute(HostCommand::Observe(HostObservation::MachineState))
    else {
        panic!("Missing live machine observation");
    };

    execute(HostCommand::Studio(StudioCommand::History(
        HistoryCommand::Index(0),
    )));
    let (_, HostValue::Studio(StudioValue::Inspection(historical))) =
        execute(HostCommand::Studio(StudioCommand::Inspect))
    else {
        panic!("Missing historical Studio inspection");
    };
    assert_eq!(historical.temporal.scrub_cursor, Some(0));
    assert_ne!(historical.cpu.d_long(0), live_data.cpu.d_long(0));

    let (game, _) = execute(HostCommand::SwitchView(ViewMode::ScreenOnly));
    assert_eq!(game.view, ViewMode::ScreenOnly);
    assert!(!game.running && !game.switch_pending);
    assert_eq!(game.generation, live.generation);
    assert_eq!(game.cck, live.cck);
    let (_, HostValue::MachineState(machine)) =
        execute(HostCommand::Observe(HostObservation::MachineState))
    else {
        panic!("Missing paused Game state");
    };
    assert_eq!(machine.cpu(), live_data.cpu);
    assert!(machine.memory_matches(&live_machine));

    let (studio, _) = execute(HostCommand::SwitchView(ViewMode::Developer));
    assert_eq!(studio.view, ViewMode::Developer);
    assert!(!studio.running && !studio.switch_pending);
    assert_eq!(studio.generation, live.generation);
    assert_eq!(studio.cck, live.cck);
    let (_, HostValue::Studio(StudioValue::Inspection(returned))) =
        execute(HostCommand::Studio(StudioCommand::Inspect))
    else {
        panic!("Missing restored Studio inspection");
    };
    assert_eq!(returned.cpu, live_data.cpu);
    assert_eq!(returned.temporal.scrub_cursor, None);
    assert_eq!(returned.temporal.len(), live_data.temporal.len());
    for index in 0..live_data.temporal.len() {
        let expected = live_data.temporal.get_chronological(index).unwrap();
        let actual = returned.temporal.get_chronological(index).unwrap();
        assert_eq!((actual.pc, actual.cck), (expected.pc, expected.cck));
    }
}

#[test]
fn game_resume_from_studio_history_keeps_live_progress_and_recordings() {
    const COUNTER_ADDRESS: u32 = 0x1008;
    const LOOP_ADDRESS: u32 = 0x1006;

    // MOVEQ #1,D0; ADDQ.W #1,$1008.W; BRA.S *; counter initialized to zero.
    let mut app = common::app_with_program(&[0x70, 1, 0x52, 0x78, 0x10, 0x08, 0x60, 0xfe, 0, 0]);
    app.set_view_mode(ViewMode::Developer);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 1000.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut harness);

    harness.get_by_label("⏸ Rec: OFF").click_accesskit();
    common::settle_harness(&mut harness);
    for _ in 0..2 {
        harness.get_by_label("⏭ Step Inst").click_accesskit();
        common::settle_harness(&mut harness);
    }
    let mut breakpoints = BreakpointManager::default();
    breakpoints.add_pc_breakpoint(LOOP_ADDRESS);
    common::command(
        harness.state_mut(),
        HostCommand::Studio(StudioCommand::SetBreakpoints(breakpoints.clone())),
    );
    common::settle_harness(&mut harness);
    let live = harness.state().host.data.as_ref().unwrap();
    assert_eq!(live.cpu.d_long(0), 1);
    assert_eq!(live.memory().read_word_debug(COUNTER_ADDRESS), 1);
    assert_eq!(live.temporal.len(), 2);
    let live_cpu = live.cpu.clone();
    let live_instructions = live.instructions_executed;
    let history: Vec<_> = (0..live.temporal.len())
        .map(|index| {
            let point = live.temporal.get_chronological(index).unwrap();
            (point.pc, point.cck)
        })
        .collect();
    let live_status = harness.state().host.status;

    harness.get_by_label("⏮ First").click_accesskit();
    common::settle_harness(&mut harness);
    let historical = harness.state().host.data.as_ref().unwrap();
    assert_eq!(historical.temporal.scrub_cursor, Some(0));
    assert_eq!(historical.cpu.d_long(0), 0);
    assert_eq!(historical.memory().read_word_debug(COUNTER_ADDRESS), 1);

    harness.get_by_label("🎮 Game View").click_accesskit();
    common::settle_harness(&mut harness);
    let game = harness.state().host.status;
    assert_eq!(game.view, ViewMode::ScreenOnly);
    assert!(!game.running);
    assert_eq!(game.cck, live_status.cck);
    assert_eq!(game.generation, live_status.generation);
    assert_eq!(*common::read_cpu(harness.state_mut()), live_cpu);

    harness.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut harness, |app| {
        app.host.status.running && app.host.status.field_number > game.field_number
    });
    tap_physical(&mut harness, "F12");

    let studio = harness.state().host.status;
    assert_eq!(studio.view, ViewMode::Developer);
    assert!(!studio.running);
    assert_eq!(studio.generation, live_status.generation);
    let returned = harness.state().host.data.as_ref().unwrap();
    assert_eq!(returned.cck, studio.cck);
    assert_eq!(returned.breakpoints, breakpoints);
    assert!(returned.instructions_executed > live_instructions);
    assert_eq!(returned.cpu.d_long(0), 1);
    assert_eq!(
        returned.memory().read_word_debug(COUNTER_ADDRESS),
        1,
        "Resuming from the historical CPU would increment the counter again"
    );
    assert!(returned.temporal.is_recording());
    assert_eq!(returned.temporal.scrub_cursor, None);
    assert_eq!(returned.temporal.len(), history.len());
    for (index, expected) in history.into_iter().enumerate() {
        let point = returned.temporal.get_chronological(index).unwrap();
        assert_eq!((point.pc, point.cck), expected);
    }

    harness.get_by_label("⏮ First").click_accesskit();
    common::settle_harness(&mut harness);
    let historical = harness.state().host.data.as_ref().unwrap();
    assert_eq!(historical.temporal.scrub_cursor, Some(0));
    assert_eq!(historical.cpu.d_long(0), 0);
}

#[test]
fn physical_step_waits_for_studio_and_advances_one_color_clock_after_acknowledgement() {
    use exchange::commands::EditRegister;

    // Enable interlace, then keep copying D0 to COLOR00. Each field draws
    // one parity of the texture, so a single visible line updates one row.
    let fixture = NativeFixture::default().data_register(0, 0xf00).program(
        0x1000,
        &[
            0x33, 0xfc, 0, 4, 0, 0xdf, 0xf1, 0x00, // MOVE.W #4,$DFF100
            0x33, 0xc0, 0, 0xdf, 0xf1, 0x80, // MOVE.W D0,$DFF180
            0x60, 0xf8, // BRA.S back to the COLOR00 write
        ],
    );
    let mut startup = Startup::default().with_native_fixture(fixture);
    startup.view = ViewMode::ScreenOnly;
    let app = EmulatorApp::with_startup(startup);
    const PAL_SIZE: [usize; 2] = [720, 568];
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 720.0))
        .renderer(common::ScreenCaptureRenderer::new(PAL_SIZE))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut harness);
    harness.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut harness, |app| app.host.status.field_number > 0);
    let running = harness.state().host.status;

    // Withhold the GUI endpoints while the app requests Studio and receives F11.
    let frontend = harness.state_mut().host.frontend.take().unwrap();
    assert!(queue_physical(&harness.ctx, running.generation, "F12"));
    harness.step();
    assert_eq!(harness.state().view_mode, ViewMode::Developer);
    assert_eq!(harness.state().host.status.view, ViewMode::ScreenOnly);
    assert!(!harness.state().host.is_idle());
    queue_physical(&harness.ctx, running.generation, "F11");
    harness.step();
    assert_eq!(harness.state().host.status.view_epoch, running.view_epoch);
    assert!(harness.state().host.data.is_none());

    harness.state_mut().host.frontend = Some(frontend);
    common::settle_harness(&mut harness);
    let stopped = harness.state().host.status;
    assert_eq!(stopped.view, ViewMode::Developer);
    assert_eq!(stopped.view_epoch, running.view_epoch + 1);
    assert_eq!(stopped.generation, running.generation);
    assert!(!stopped.running);
    assert_eq!(harness.state().host.data.as_ref().unwrap().cck, stopped.cck);
    assert!(common::snapshot(harness.state_mut()).field_finished());

    tap_physical(&mut harness, "F11");
    let stepped = harness.state().host.status;
    assert!(!stepped.running);
    assert_eq!(stepped.cck, stopped.cck + 1);
    assert_eq!(stepped.generation, running.generation);
    assert_eq!(harness.state().host.data.as_ref().unwrap().cck, stepped.cck);

    const PAL_LINE_CCKS: u16 = 227;
    let mid_line = common::snapshot(harness.state_mut());
    let (mid_hpos, mid_vpos) = mid_line.beam_position();
    assert!((1..PAL_LINE_CCKS).contains(&mid_hpos));
    harness.get_by_label("Step Line").click_accesskit();
    common::settle_harness(&mut harness);
    let line = common::snapshot(harness.state_mut());
    assert_eq!(
        line.cck(),
        stepped.cck + u64::from(PAL_LINE_CCKS - mid_hpos)
    );
    assert_eq!(line.beam_position(), (0, mid_vpos + 1));

    // The first step was in vertical blank. Reach the first visible PAL
    // line, where there is no preceding visible row left to finish.
    const PAL_FIRST_VISIBLE_LINE: u16 = 28;
    assert!(mid_vpos + 1 < PAL_FIRST_VISIBLE_LINE);
    for _ in mid_vpos + 1..PAL_FIRST_VISIBLE_LINE {
        harness
            .state_mut()
            .host
            .queue(HostCommand::Studio(StudioCommand::StepLine));
        common::wait_harness(&mut harness, |app| !app.host.status.running);
    }
    let visible_start = common::snapshot(harness.state_mut());
    assert_eq!(visible_start.beam_position(), (0, PAL_FIRST_VISIBLE_LINE));
    harness
        .state_mut()
        .host
        .queue(HostCommand::Studio(StudioCommand::SetRegister {
            register: EditRegister::D(0),
            value: 0x00f,
        }));
    common::settle_harness(&mut harness);
    let before = harness.state().host.presented.unwrap();
    assert_eq!(before.cck, visible_start.cck());
    assert!(before.interlaced);
    let (screen_id, before_pixels) = common::ScreenCaptureRenderer::with_capture(|screen| {
        (screen.id.unwrap(), screen.pixels.clone())
    });

    harness.get_by_label("Step Line").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    let line = common::snapshot(harness.state_mut());
    assert_eq!(line.cck(), visible_start.cck() + u64::from(PAL_LINE_CCKS));
    assert_eq!(line.beam_position(), (0, PAL_FIRST_VISIBLE_LINE + 1));
    let after = harness.state().host.presented.unwrap();
    assert_eq!(after.cck, line.cck());
    assert_eq!(after.generation, running.generation);
    assert_eq!(after.view_epoch, stopped.view_epoch);
    assert!(after.interlaced && !after.complete);
    assert_eq!(after.field_odd, before.field_odd);
    assert!(
        harness.output().shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == screen_id
        )),
        "Studio did not draw the captured texture"
    );

    let [width, height] = PAL_SIZE;
    common::ScreenCaptureRenderer::with_capture(|updated| {
        assert_eq!(updated.id, Some(screen_id));
        assert_eq!(before_pixels.len(), width * height);
        assert_eq!(updated.pixels.len(), width * height);
        let expected_row = usize::from(before.field_odd);
        for (row, (old, new)) in before_pixels
            .chunks_exact(width)
            .zip(updated.pixels.chunks_exact(width))
            .enumerate()
        {
            if row == expected_row {
                assert_ne!(old[width / 2], egui::Color32::BLUE);
                assert_eq!(new[width / 2], egui::Color32::BLUE);
            } else {
                assert!(new == old, "Step Line also changed texture row {row}");
            }
        }
    });

    harness.get_by_label("🎮 Game View").click_accesskit();
    common::settle_harness(&mut harness);
    let paused = harness.state().host.status;
    assert_eq!(paused.view, ViewMode::ScreenOnly);
    assert!(!paused.running);
    assert!(common::snapshot(harness.state_mut()) == line);

    // Send both requests before the owner can acknowledge either of them.
    let frontend = harness.state_mut().host.frontend.take().unwrap();
    for requested in [ViewMode::Developer, ViewMode::ScreenOnly] {
        assert!(queue_physical(&harness.ctx, paused.generation, "F12"));
        harness.step();
        assert_eq!(harness.state().view_mode, requested);
        assert_eq!(harness.state().host.status.view_epoch, paused.view_epoch);
    }
    harness.state_mut().host.frontend = Some(frontend);
    common::settle_harness(&mut harness);
    queue_physical(&harness.ctx, paused.generation, "F11");
    common::settle_harness(&mut harness);
    let returned = harness.state().host.status;
    assert_eq!(returned.view, ViewMode::ScreenOnly);
    assert_eq!(returned.view_epoch, paused.view_epoch + 2);
    assert_eq!(returned.generation, paused.generation);
    assert!(!returned.running);
    assert!(common::snapshot(harness.state_mut()) == line);
    assert!(harness.state().file_error.is_none());
}

#[test]
fn first_studio_entry_keeps_stopped_inspection_when_run_arrives_before_ack() {
    let app = EmulatorApp::with_startup(game_startup());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 720.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut harness);
    harness.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut harness, |app| app.host.status.field_number > 0);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    let stopped = harness.state().host.status;
    assert_eq!(stopped.view, ViewMode::ScreenOnly);
    assert!(harness.state().host.data.is_none());

    // Deliver both shortcuts before the GUI can receive the Studio acknowledgement.
    for key in ["F12", "F5"] {
        for pressed in [true, false] {
            assert!(gui::keyboard_input::receive_key(
                &harness.ctx,
                common::keyboard::key(key, pressed),
                Some(stopped.generation),
            ));
        }
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        harness.step();
        let host = &harness.state().host;
        if host.status.view == ViewMode::Developer
            && host.status.continuous_run
            && host.is_idle()
            && host
                .presented
                .is_some_and(|frame| frame.cck > stopped.cck && frame.complete)
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Studio did not resume and receive a live frame: {:?}",
            host.status,
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let host = &harness.state().host;
    let retained = host
        .data
        .as_ref()
        .expect("Studio must keep the stopped inspection while running");
    assert_eq!(retained.cck, stopped.cck);
    assert_eq!(host.status.generation, stopped.generation);
    assert_eq!(host.status.view_epoch, stopped.view_epoch + 1);
    harness.get_by_label("CPU Registers");
    assert!(harness
        .query_by_label("Preparing debugger inspection...")
        .is_none());
    let studio_texture = harness
        .ctx
        .tex_manager()
        .read()
        .allocated()
        .find_map(|(id, texture)| (texture.name == "Studio display").then_some(*id))
        .expect("Studio must upload the resumed Amiga image");
    let output = harness.output();
    assert!(harness
        .ctx
        .tessellate(output.shapes.clone(), output.pixels_per_point)
        .iter()
        .any(|draw| matches!(&draw.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == studio_texture)));
}

#[test]
fn game_toolbar_and_player_controls_follow_the_machine_owner() {
    let app = EmulatorApp::with_startup(game_startup());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 720.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut harness);

    for label in [
        "File",
        "▶ Run",
        "⏹ Stop",
        "Debug View",
        "Debug",
        "Setup",
        "Slower",
        "Faster",
        "1x",
        "FPS",
        "Step Frame",
        "Step Line",
        "⏭ Step Inst",
        "▶ Step CCK",
        "⏮ Rewind",
        "Export state…",
        "Import state…",
    ] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
    assert!(harness.query_by_label_contains("ROM:").is_none());
    assert!(harness.query_by_label_contains("F12").is_none());
    assert_eq!(harness.get_all_by_label_contains("FPS: ").count(), 1);
    harness.get_by_label("FPS: 0.0");
    assert!(harness.query_by_label("State").is_none());
    harness.get_by_label("Quick save").click_accesskit();
    common::settle_harness(&mut harness);
    assert!(harness.state().host.status.has_quicksave);
    tap_physical(&mut harness, "F12");
    let edit = common::command(
        harness.state_mut(),
        HostCommand::Studio(StudioCommand::SetRegister {
            register: gui::EditRegister::D(0),
            value: 123,
        }),
    );
    assert!(edit.value.is_ok());
    assert_eq!(common::inspect(harness.state_mut()).cpu.d_long(0), 123);
    harness.get_by_label("🎮 Game View").click_accesskit();
    common::settle_harness(&mut harness);
    harness.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut harness, |app| app.host.status.running);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    let report = common::command(
        harness.state_mut(),
        HostCommand::Observe(HostObservation::Execution {
            data_register: 0,
            word_address: None,
        }),
    );
    assert!(matches!(
        report.value,
        Ok(HostValue::Execution {
            data_register: 0,
            ..
        })
    ));
    assert!(harness
        .state()
        .toast_message
        .as_ref()
        .unwrap()
        .0
        .contains("Quicksave restored"));

    let generation = harness.state().host.status.generation;
    harness.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut harness, |app| {
        app.host.status.running && app.host.status.fps > 0.0
    });
    assert!(harness.state().host.status.field_number > 0);
    let measured = harness.state().host.status.fps;
    assert_eq!(harness.get_all_by_label_contains("FPS: ").count(), 1);
    harness.get_by_label(&format!("FPS: {measured:.1}"));
    assert!(harness.query_by_label("Resume").is_none());

    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| {
        !app.host.status.running && !app.host.status.pause_pending
    });
    assert_eq!(harness.state().host.status.generation, generation);
    assert_eq!(harness.state().host.status.fps, 0.0);
    harness.get_by_label("FPS: 0.0");
    harness.get_by_label("Resume");
    assert!(harness.query_by_label("Pause").is_none());

    harness
        .query_all(by().role(egui::accesskit::Role::ComboBox))
        .next()
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut harness);
    harness.get_by_label("Light").click_accesskit();
    common::settle_harness(&mut harness);
    assert_eq!(harness.state().game_appearance.theme, gui::AppTheme::Light);
    harness
        .query_all(by().role(egui::accesskit::Role::ComboBox))
        .nth(1)
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut harness);
    harness.get_by_label("125%").click_accesskit();
    common::settle_harness(&mut harness);
    assert_eq!(harness.ctx.zoom_factor(), 1.25);
    tap_physical(&mut harness, "F12");
    assert_eq!(harness.state().view_mode, ViewMode::Developer);
    assert_eq!(
        harness.state().studio.appearance,
        gui::ViewAppearance::default()
    );
    assert_eq!(harness.ctx.zoom_factor(), 1.0);
    assert!(harness.ctx.global_style().visuals.dark_mode);
    for label in [
        "File",
        "State",
        "Snapshot files",
        "Export state file…",
        "Import state file…",
    ] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
    assert!(harness.query_by_label_contains("ROM:").is_none());
    harness.get_by_label("Step Line");
    harness.get_by_label("Step Frame");
    harness
        .query_all(by().role(egui::accesskit::Role::ComboBox))
        .nth(1)
        .unwrap()
        .click_accesskit();
    common::settle_harness(&mut harness);
    harness.get_by_label("150%").click_accesskit();
    common::settle_harness(&mut harness);
    assert_eq!(harness.state().studio.appearance.zoom_factor, 1.5);

    tap_physical(&mut harness, "F12");
    assert_eq!(harness.state().view_mode, ViewMode::ScreenOnly);
    assert_eq!(harness.ctx.zoom_factor(), 1.25);
    assert!(!harness.ctx.global_style().visuals.dark_mode);
    assert_eq!(harness.state().game_appearance.theme, gui::AppTheme::Light);
    assert_eq!(harness.state().studio.appearance.theme, gui::AppTheme::Dark);
    assert_eq!(harness.state().studio.appearance.zoom_factor, 1.5);
}

#[test]
fn library_toolbar_returns_to_the_same_paused_session() {
    use gui::player::PlayerScreen;

    let app = EmulatorApp::with_startup(game_startup());
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 780.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut h);
    let generation = h.state().host.status.generation;
    for width in [1280.0, 340.0] {
        h.set_size(egui::vec2(width, 780.0));
        common::settle_harness(&mut h);
        let cck = h.state().host.status.cck;
        common::command(h.state_mut(), HostCommand::Run)
            .value
            .unwrap();
        common::wait_harness(&mut h, |app| {
            app.host.status.running && app.host.status.cck > cck
        });
        h.state_mut().player.captured = true;
        common::settle_harness(&mut h);
        assert!(h.state().player.captured);

        let library = h.get_by_label("Library");
        assert!(h.ctx.content_rect().contains_rect(library.rect()));
        assert!(library.rect().top() < 60.0);
        assert!(h.query_by_label("Manual setup").is_none());
        library.click_accesskit();
        common::wait_harness(&mut h, |app| {
            !app.host.status.running && !app.host.status.pause_pending
        });
        assert_eq!(h.state().player.screen, PlayerScreen::Library);
        assert!(!h.state().player.captured);
        let paused_cck = h.state().host.status.cck;
        let before = common::snapshot(h.state_mut());
        for label in ["Library", "Configurations", "Return to session"] {
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label(label).rect()),
                "{label}"
            );
        }
        assert!(h.query_by_label("Debug").is_none());
        assert!(h.query_by_label("Manual setup").is_none());
        assert!(h.query_by_label("Start").is_none());
        h.get_by_label("Configurations").click_accesskit();
        common::settle_harness(&mut h);
        assert_eq!(h.state().player.screen, PlayerScreen::Configuration);
        assert!(h.query_by_label("Manual setup").is_none());
        assert!(h.query_by_label("Start").is_none());
        h.get_by_label("Return to session").click_accesskit();
        common::settle_harness(&mut h);
        assert_eq!(h.state().player.screen, PlayerScreen::Session);
        assert_eq!(h.state().host.status.generation, generation);
        assert!(!h.state().host.status.running);
        assert_eq!(h.state().host.status.cck, paused_cck);
        assert_eq!(common::snapshot(h.state_mut()), before);
    }
}

#[test]
fn bundled_help_opens_and_closes_without_replacing_or_pausing_the_session() {
    use gui::player::PlayerScreen;

    let app = EmulatorApp::with_startup(game_startup());
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut h);
    let before = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    const TITLE: &str = "Playing on desktop";
    const OPENING: &str = "Game View shows the running Amiga";
    const ESCAPE_PASSAGE: &str = "In the native app, Escape goes to the Amiga";
    let screen = |h: &Harness<'_, EmulatorApp>| {
        h.ctx
            .read_response(egui::Id::unique("game-screen-input"))
            .unwrap()
            .interact_rect
    };
    common::wait_harness(&mut h, |app| app.host.presented.is_some());
    let full_display = screen(&h);
    assert!(h.query_by_label(TITLE).is_none());
    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);
    let title = common::help::assert_start(&h, TITLE, OPENING);
    assert!(common::help::visible_text_rows(&h, ESCAPE_PASSAGE).is_some());
    h.get_by_label("Open Configurations");
    assert!(h
        .ctx
        .content_rect()
        .contains_rect(h.get_by_label("Resume").rect()));
    let constrained_display = screen(&h);
    assert!(constrained_display.width() < full_display.width());
    let info = h.state().host.presented.unwrap();
    assert!(
        (constrained_display.aspect_ratio() - info.width as f32 / info.height as f32).abs() < 0.01
    );
    common::help::scroll_to_section(&mut h, title, "Capture a screenshot or cover");
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), before);
    h.get_by_label("Close").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.query_by_label(TITLE).is_none());
    assert!(
        h.ctx.interactive_rects_last_pass().contains(&full_display),
        "The full Game display was not restored in the closed layout"
    );
    // Outside a frame, read_response can prefer the previous pass's widget rect.
    h.step();
    assert_eq!(screen(&h), full_display);
    assert_eq!(common::snapshot(h.state_mut()), before);
    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);
    common::help::assert_start(&h, TITLE, OPENING);

    h.set_size(egui::vec2(600.0, 720.0));
    common::settle_harness(&mut h);
    common::help::assert_start(&h, TITLE, OPENING);
    h.get_by_label("Game controls").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Quick save");
    h.get_by_label("Quick load");
    for label in ["Export state…", "Import state…"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    assert!(h
        .ctx
        .content_rect()
        .contains_rect(h.get_by_label("Resume").rect()));
    h.get_by_label("Resume").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    let field = h.state().host.status.field_number;
    h.get_by_label("Close").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.field_number > field);
    h.get_by_label("Help").click_accesskit();
    let field = h.state().host.status.field_number;
    common::wait_harness(&mut h, |app| app.host.status.field_number > field);
    common::help::assert_start(&h, TITLE, OPENING);
    assert!(h
        .ctx
        .content_rect()
        .contains_rect(h.get_by_label("Pause").rect()));
    h.get_by_label("Close").click_accesskit();
    common::settle_harness(&mut h);
    assert!(h.query_by_label(TITLE).is_none());
    h.get_by_label("Pause");
    assert!(h.state().host.status.running);
    assert_eq!(h.state().host.status.generation, generation);

    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);
    h.get_by_label("Open Configurations").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.player.screen == PlayerScreen::Configuration && !app.host.status.running
    });
    h.get_by_label("Cancel");
    assert!(h.query_by_label(TITLE).is_none());
    assert_eq!(h.state().host.status.generation, generation);
}

#[test]
fn open_game_help_uses_the_selected_theme_and_interface_zoom() {
    const TITLE: &str = "Playing on desktop";
    const PASSAGE: &str = "In the native app, Escape goes to the Amiga";
    let mut app = EmulatorApp::with_startup(game_startup());
    app.game_appearance.theme_selected = true;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut h);
    h.get_by_label("Help").click_accesskit();
    common::settle_harness(&mut h);

    let passage_style = |h: &Harness<'_, EmulatorApp>| {
        common::help::assert_start(h, TITLE, PASSAGE);
        h.output()
            .shapes
            .iter()
            .find_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                if !text.galley.text().starts_with(PASSAGE) {
                    return None;
                }
                let sections = &text.galley.job.sections;
                let code = sections
                    .iter()
                    .find(|section| section.format.font_id.family == egui::FontFamily::Monospace)
                    .expect("the Escape key is an inline code span");
                Some((
                    sections[0].format.color,
                    code.format.background,
                    text.galley.pixels_per_point,
                ))
            })
            .expect("the opening instructions are painted in Help")
    };
    let choose = |h: &mut Harness<'_, EmulatorApp>, combo, option| {
        h.query_all(by().role(egui::accesskit::Role::ComboBox))
            .nth(combo)
            .unwrap()
            .click_accesskit();
        common::settle_harness(h);
        h.get_by_label(option).click_accesskit();
        common::settle_harness(h);
    };

    let (dark_text, dark_code, scale) = passage_style(&h);
    choose(&mut h, 0, "Light");
    let (light_text, light_code, light_scale) = passage_style(&h);
    let style = h.ctx.global_style();
    assert_eq!(light_text, style.visuals.text_color());
    assert_eq!(light_code, style.visuals.code.bg_color);
    assert_ne!(dark_text, light_text);
    assert_ne!(dark_code, light_code);
    assert_eq!(light_scale, scale);

    choose(&mut h, 1, "125%");
    assert_eq!(h.ctx.zoom_factor(), 1.25);
    assert_eq!(passage_style(&h), (light_text, light_code, scale * 1.25));
}

#[test]
fn game_shortcuts_cannot_start_debugger_work() {
    let mut app = EmulatorApp::with_startup(game_startup());
    let before = common::snapshot(&mut app);
    let ctx = egui::Context::default();
    for (key, modifiers) in [
        (egui::Key::F10, egui::Modifiers::NONE),
        (egui::Key::F11, egui::Modifiers::NONE),
        (egui::Key::F11, egui::Modifiers::SHIFT),
        (egui::Key::F8, egui::Modifiers::NONE),
        (egui::Key::T, egui::Modifiers::ALT),
    ] {
        let _ = ctx.run_test_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui)
            },
        );
    }
    assert_eq!(common::snapshot(&mut app), before);
    assert!(app.host.data.is_none());
    app.set_view_mode(ViewMode::Developer);
    assert!(!common::inspect(&mut app).temporal.is_recording());
    assert!(common::inspect(&mut app).trace.is_empty());
    assert!(app.studio.show_microcode);
}

#[test]
fn capture_guidance_remains_visible_in_both_views_and_compact_windows() {
    for view in [ViewMode::ScreenOnly, ViewMode::Developer] {
        let mut app = EmulatorApp::default();
        app.set_view_mode(view);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(720.0, 600.0))
            .build_ui_state(
                |ui, app: &mut EmulatorApp| {
                    common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                    app.update_ui(ui)
                },
                app,
            );
        common::settle_harness(&mut harness);
        let bounds = harness
            .get_by_label("Mouse free. Click the Amiga display to capture it.")
            .accesskit_node()
            .bounding_box()
            .unwrap();
        assert!(bounds.y0 >= 0.0 && bounds.y1 < 150.0);
        assert!(bounds.x0 >= 0.0 && bounds.x1 <= 720.0);
    }
}

#[test]
fn game_toolbar_uses_one_row_when_wide_and_wraps_at_larger_zoom() {
    let mut app = EmulatorApp::default();
    app.set_view_mode(ViewMode::ScreenOnly);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 740.0))
        .build_ui_state(common::show_full_viewport, app);
    common::settle_harness(&mut h);
    let positions = |h: &Harness<'_, EmulatorApp>| {
        [
            "Library",
            "PAUSED",
            "−",
            "Speed 1.00x",
            "+",
            "FPS: 0.0",
            "Image scale",
            "Mouse free. Click the Amiga display to capture it.",
        ]
        .map(|label| {
            let rect = h.get_by_label(label).rect();
            assert!(
                h.ctx.content_rect().contains_rect(rect),
                "Clipped {label}: {rect:?}"
            );
            rect.center().y
        })
    };
    let wide_rows = positions(&h);
    assert!(wide_rows.iter().all(|y| (*y - wide_rows[0]).abs() < 5.0));

    h.set_size(egui::vec2(640.0, 740.0));
    h.step();
    h.ctx.set_zoom_factor(1.5);
    common::settle_harness(&mut h);
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    assert!((h.ctx.content_rect().width() - 640.0 / 1.5).abs() < 1.0);
    let narrow_rows = positions(&h);
    assert!(narrow_rows[7] > narrow_rows[0] + 8.0);
    assert!((narrow_rows[2] - narrow_rows[4]).abs() < 5.0);
}

#[test]
fn shortcut_hover_shows_active_bindings_and_only_applicable_equivalents() {
    use gui::player::PlayerScreen;

    let library = tempfile::tempdir().unwrap();
    let app = common::with_library_configuration(game_startup(), library.path());
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(common::show_full_viewport, app);
    h.ctx
        .global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    common::settle_harness(&mut h);

    let hover_control = |h: &mut Harness<'_, EmulatorApp>, label| {
        h.remove_cursor();
        common::settle_harness(h);
        h.get_by_label(label).hover();
        common::settle_harness(h);
    };
    hover_control(&mut h, "Resume");
    h.get_by_label("Keyboard: F5");
    h.get_by_label_contains("Resume the same machine");

    h.state_mut().navigate_player(PlayerScreen::Configuration);
    common::settle_harness(&mut h);
    h.get_by_label("F5").click_accesskit();
    common::settle_harness(&mut h);
    tap_physical(&mut h, "F7");
    h.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut h);
    hover_control(&mut h, "Resume");
    h.get_by_label("Keyboard: F7");
    assert!(h.query_by_label("Keyboard: F5").is_none());
    tap_physical(&mut h, "F7");
    common::wait_harness(&mut h, |app| app.host.status.running);
    hover_control(&mut h, "Pause");
    h.get_by_label("Keyboard: F7");
    h.get_by_label("Pause after the current video field completes.");

    tap_physical(&mut h, "F7");
    common::wait_harness(&mut h, |app| !app.host.status.running);
    hover_control(&mut h, "Reset");
    h.get_by_label_contains("Reset and run the current machine");
    assert!(h.query_by_label_contains("Keyboard:").is_none());

    tap_physical(&mut h, "F12");
    assert_eq!(h.state().view_mode, ViewMode::Developer);
    hover_control(&mut h, "🎮 Game View");
    h.get_by_label("Keyboard: F12");
    hover_control(&mut h, "Step Frame");
    h.get_by_label("Keyboard: Shift+F11");
    let frame = h.state().host.status.field_number;
    let generation = h.state().host.status.generation;
    gui::keyboard_input::receive_key(
        &h.ctx,
        common::keyboard::key("ShiftLeft", true),
        Some(generation),
    );
    tap_physical(&mut h, "F11");
    gui::keyboard_input::receive_key(
        &h.ctx,
        common::keyboard::key("ShiftLeft", false),
        Some(generation),
    );
    common::wait_harness(&mut h, |app| app.host.status.field_number > frame);
    assert!(!h.state().host.status.running);
}

fn tap_physical(h: &mut Harness<'_, EmulatorApp>, key: &str) {
    let generation = h.state().host.status.generation;
    assert!(queue_physical(&h.ctx, generation, key));
    common::settle_harness(h);
}

fn queue_physical(ctx: &egui::Context, generation: u64, key: &str) -> bool {
    let mut handled = true;
    for pressed in [true, false] {
        handled &= gui::keyboard_input::receive_key(
            ctx,
            common::keyboard::key(key, pressed),
            Some(generation),
        );
    }
    handled
}
