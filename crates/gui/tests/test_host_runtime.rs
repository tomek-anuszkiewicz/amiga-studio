#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::TestContext as _;
use exchange::commands::HostCommand;
use std::time::{Duration, Instant};

#[test]
fn developer_image_click_admits_input_and_window_focus_loss_releases_it() {
    use exchange::input::HostInputEvent;

    let mut app = common::app_with_program(&[0x4e, 0x71, 0x60, 0xfc]);
    let context = egui::Context::default();
    common::settle(&mut app, &context);
    assert_eq!(app.view_mode, gui::ViewMode::Developer);
    app.host.queue(HostCommand::Run);
    common::settle(&mut app, &context);
    assert!(app.host.status.continuous_run);
    let draw = |app: &mut gui::EmulatorApp, focused, events| {
        let _ = context.run_test_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1080.0),
                )),
                focused,
                events,
                ..Default::default()
            },
            |ui| app.update_ui(ui),
        );
    };
    draw(&mut app, true, vec![]);
    common::settle(&mut app, &context);
    let sender = app.host.frontend.as_ref().unwrap().input.clone();
    let generation = app.host.status.generation;
    let press = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !sender.try_host_event(
            HostInputEvent::MouseButtons {
                port: 0,
                left: true,
                right: true,
                middle: true,
            },
            generation,
        ) {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    };
    let sample = |app: &mut gui::EmulatorApp, focused| {
        let before = app.host.status.input_deliveries;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            // Honor repaint retries while preserving the simulated window focus.
            draw(app, focused, vec![]);
            // Direct owner polling must not consume GUI-owned command replies.
            if app.host.status.input_deliveries >= before + 2 && app.host.is_idle() {
                break;
            }
            assert!(Instant::now() < deadline, "Input delivery did not progress");
            std::thread::sleep(Duration::from_millis(1));
        }
        let input = common::observe_input(app, None);
        (input.ciaa_port_a_inputs & 0x40, input.potgor & 0x0500)
    };

    // Developer view keeps the mouse free until the image is clicked.
    press();
    assert_eq!(sample(&mut app, true), (0x40, 0x0500));
    let image_id = egui::Id::unique("studio-screen-input");
    let center = context.read_response(image_id).unwrap().rect.center();
    for pressed in [true, false] {
        draw(
            &mut app,
            true,
            vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    common::settle(&mut app, &context);
    assert!(app.player.captured);
    press();
    assert_eq!(sample(&mut app, true), (0, 0));

    // Losing application focus releases held controls and rejects fresh presses.
    draw(&mut app, false, vec![egui::Event::WindowFocused(false)]);
    assert_eq!(sample(&mut app, false), (0x40, 0x0500));
    press();
    assert_eq!(sample(&mut app, false), (0x40, 0x0500));
}

#[test]
fn reset_changes_generation_and_releases_old_output_without_displaying_it() {
    let (mut app, context, initial, mut screen) = app_with_unread_pictures();
    app.host.queue(HostCommand::Reset);
    let drawing = context.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
    screen.apply(&drawing);
    assert_eq!(app.host.status.generation, initial.generation);
    assert_eq!(app.host.presented, Some(initial));
    assert_eq!(screen.pixels.last(), Some(&INITIAL_COLOR));
    drop(drawing);

    common::settle(&mut app, &context);
    let restored = app.host.presented.unwrap();
    assert_eq!(app.host.status.generation, initial.generation + 1);
    assert_eq!(restored.generation, app.host.status.generation);
    assert_eq!(restored.cck, 0);
    assert_eq!(restored.publication, initial.publication + 3);
    assert!(restored.request_id.is_some());
}

#[test]
fn reset_reply_and_video_handoff_cannot_publish_an_obsolete_or_lose_a_new_image() {
    let (mut app, context, initial, mut screen) = app_with_unread_pictures();
    app.host.queue(HostCommand::Reset);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let drawing = context.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
        screen.apply(&drawing);
        if app.host.presented.is_some_and(|frame| frame != initial) {
            let frame = app.host.presented.unwrap();
            assert_eq!(app.host.status.generation, initial.generation + 1);
            assert_eq!(frame.generation, app.host.status.generation);
            assert_eq!(frame.cck, 0);
            assert!(frame.request_id.is_some());
            break;
        }
        assert_eq!(screen.pixels.last(), Some(&INITIAL_COLOR));
        assert!(Instant::now() < deadline, "Reset image was lost");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn library_navigation_pauses_the_outgoing_machine_while_restore_waits() {
    use egui_kittest::{kittest::Queryable, Harness};
    use exchange::commands::{HostObservation, RestoreMedia};
    use exchange::host_runtime::ExecutionGate;
    use exchange::test_support::NativeFixture;
    use gui::player::PlayerScreen;

    let gate = ExecutionGate::closed();
    let mut startup = exchange::Startup::default();
    startup.view = gui::ViewMode::ScreenOnly;
    startup.execution_gate = Some(gate.clone());
    let fixture = NativeFixture::default().program(0x1000, &[0x60, 0xfe]);
    let mut app = gui::EmulatorApp::with_startup(startup.with_native_fixture(fixture));
    app.player.screen = PlayerScreen::Session;
    let json = common::snapshot_json(&mut app);
    app.host.queue(HostCommand::Run);
    common::settle(&mut app, &egui::Context::default());
    let running = app.host.status;
    assert!(running.running);

    gate.open();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let observed = common::idle_command(
            &mut app,
            HostCommand::Observe(HostObservation::Input { key: None }),
        );
        if observed.status.publication >= running.publication + 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Missing a reserved running picture"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    // Keep one picture borrowed and the second unread while the toolbar runs.
    let (unused, _) = exchange::queues(exchange::Wake::new(|_| {}));
    let mut reserved = std::mem::replace(
        &mut app.host.frontend.as_mut().unwrap().pictures,
        unused.pictures,
    );
    let held = reserved.try_recv().unwrap().unwrap();

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(|ui, app: &mut gui::EmulatorApp| app.update_ui(ui), app);
    harness.state_mut().host.queue(HostCommand::RestorePlayer {
        show_game: false,
        json,
        media: RestoreMedia::default(),
        game_id: None,
        ports: running.ports,
        resume: true,
    });
    harness.step();
    harness.get_by_label("+").click_accesskit();
    harness.step();
    harness.get_by_label("Library").click_accesskit();

    let deadline = Instant::now() + Duration::from_secs(10);
    let stopped = loop {
        harness.step();
        let app = harness.state();
        let status = app.host.status;
        assert_eq!(status.generation, running.generation);
        if app.player.screen == PlayerScreen::Library && !status.running && !status.pause_pending {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "Library did not pause the outgoing generation: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(stopped.cck > running.cck);
    assert_eq!(stopped.speed, running.speed);
    assert!(!stopped.manually_paused);
    harness.step();
    assert_eq!(harness.state().host.status.cck, stopped.cck);

    drop(held);
    harness.state_mut().host.frontend.as_mut().unwrap().pictures = reserved;
    common::wait_harness(&mut harness, |app| {
        app.host.status.generation == running.generation + 1
            && !app.host.status.running
            && app.host.is_idle()
    });
    let app = harness.state();
    assert_eq!(app.player.screen, PlayerScreen::Library);
    assert_eq!(app.host.status.speed, running.speed * 2.0);
    assert!(!app.host.status.manually_paused);
    assert!(app.file_error.is_none());
}

const INITIAL_COLOR: egui::Color32 = egui::Color32::from_rgb(0x3d, 0x6a, 0xa9);

fn app_with_unread_pictures() -> (
    gui::EmulatorApp,
    egui::Context,
    exchange::video::FrameInfo,
    common::ScreenCapture,
) {
    use exchange::commands::HostObservation;
    use exchange::host_runtime::ExecutionGate;
    use exchange::test_support::NativeFixture;
    use exchange::Startup;

    let gate = ExecutionGate::closed();
    let mut startup = Startup::default();
    startup.execution_gate = Some(gate.clone());
    let fixture = NativeFixture::default()
        .program(0x1000, &[0x4e, 0x71, 0x60, 0xfc])
        .picture_color(0xff3d6aa9);
    let mut app = gui::EmulatorApp::with_startup(startup.with_native_fixture(fixture));
    let context = egui::Context::default();
    let drawing = common::settle(&mut app, &context);
    let initial = app.host.presented.unwrap();
    let mut screen = common::ScreenCapture::new([initial.width, initial.height]);
    screen.apply(&drawing);
    assert_eq!(screen.pixels.last(), Some(&INITIAL_COLOR));
    drop(drawing);

    app.host.queue(HostCommand::Run);
    common::settle(&mut app, &context);
    assert!(app.host.status.continuous_run);
    gate.open();

    // Leave two eligible running pictures unread by withholding further UI frames.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let observation = common::idle_command(
            &mut app,
            HostCommand::Observe(HostObservation::Execution {
                data_register: 0,
                word_address: None,
            }),
        );
        assert!(observation.value.is_ok());
        if observation.status.publication >= initial.publication + 2 {
            assert_eq!(observation.status.publication, initial.publication + 2);
            assert_eq!(observation.status.generation, initial.generation);
            break;
        }
        assert!(Instant::now() < deadline, "Old pictures were not queued");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.host.presented, Some(initial));
    (app, context, initial, screen)
}

#[test]
fn fatal_owner_failure_wakes_gui_rejects_commands_and_requires_no_shutdown_reply() {
    use egui::{RawInput, ViewportCommand, ViewportEvent, ViewportId};
    use exchange::commands::StudioCommand;
    use exchange::host_runtime::HostRuntimeError;
    use exchange::test_support::NativeFixture;

    for command in [
        HostCommand::Run,
        HostCommand::Studio(StudioCommand::StepInstruction),
        HostCommand::Studio(StudioCommand::StepCck),
        HostCommand::Studio(StudioCommand::StepField),
    ] {
        let context = egui::Context::default();
        let (request_wake, immediate_worker_wake) = async_channel::bounded(1);
        let gui_thread = std::thread::current().id();
        context.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() && std::thread::current().id() != gui_thread {
                let _ = request_wake.try_send(());
            }
        });
        let fixture = NativeFixture::default()
            .program(0x1000, &[0x4e, 0x71, 0x60, 0xfc])
            .fail_instruction_read();
        let mut app = common::app_with_fixture(fixture);
        // Start the worker before the first layout can schedule its own repaint.
        for _ in 0..2 {
            let _ = context.run_logic(&RawInput::default(), |_| {});
        }
        app.poll_host(&context);
        let startup_deadline = Instant::now() + Duration::from_secs(10);
        while immediate_worker_wake.is_empty() {
            assert!(
                Instant::now() < startup_deadline,
                "Startup did not wake the GUI"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        common::settle(&mut app, &context);
        assert!(app.host.presented.is_some());
        let _ = immediate_worker_wake.try_recv();
        // Clear pending repaints without asking the application to poll its queues.
        for _ in 0..2 {
            let _ = context.run_logic(&RawInput::default(), |_| {});
        }
        assert!(!context.has_requested_repaint());

        let before = app.host.status;
        let deadline = Instant::now() + Duration::from_secs(10);
        let step_cck = matches!(command, HostCommand::Studio(StudioCommand::StepCck));
        let mut pending = command;
        let mut request_id = u64::MAX - 16;
        'trigger: loop {
            assert!(
                Instant::now() < deadline,
                "Fatal failure did not wake the GUI"
            );
            let at_step = app.host.status;
            let frontend = app.host.frontend.as_mut().unwrap();
            while let Err(busy) = frontend
                .commands
                .try_send(at_step.request(request_id, pending))
            {
                pending = busy.0;
                assert!(
                    Instant::now() < deadline,
                    "Fatal trigger could not be submitted"
                );
                std::thread::yield_now();
            }
            loop {
                if immediate_worker_wake.try_recv().is_ok() {
                    let _ = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
                    if app.file_error.is_some() {
                        break 'trigger;
                    }
                    // A CCK can finish before the CPU reaches the injected read.
                    if step_cck && app.host.status.cck > at_step.cck {
                        assert_eq!(app.host.status.cck, at_step.cck + 1);
                        pending = HostCommand::Studio(StudioCommand::StepCck);
                        request_id -= 1;
                        // Give the next worker wake a fresh repaint request.
                        for _ in 0..2 {
                            let _ = context.run_logic(&RawInput::default(), |_| {});
                        }
                        continue 'trigger;
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "Fatal failure did not wake the GUI"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let failure = app.host.runtime.as_ref().unwrap().error().unwrap();
        let failed_cck = app.host.status.cck;
        let frontend = app.host.frontend.as_mut().unwrap();
        let HostRuntimeError::Fatal(message) = &failure else {
            panic!("Lost fatal diagnostic: {failure:?}");
        };
        assert_eq!(message, "Injected internal invariant for GUI shutdown");
        for command in [HostCommand::Run, HostCommand::Reset, HostCommand::Shutdown] {
            assert!(frontend
                .commands
                .try_send(before.request(1, command))
                .is_err());
            assert_eq!(frontend.events.try_recv().unwrap_err(), failure);
        }
        assert!(frontend.pictures.try_recv().unwrap().is_none());
        assert_eq!(
            app.host
                .runtime
                .as_mut()
                .unwrap()
                .finish_shutdown()
                .unwrap_err(),
            failure
        );

        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(ViewportEvent::Close);
        let output = context.run_test_ui(input, |ui| app.update_ui(ui));
        assert_eq!(app.file_error.as_deref(), Some(message.as_str()));
        assert!(!app.host.status.running);
        assert_eq!(app.host.status.cck, failed_cck);
        assert_eq!(app.host.status.field_number, 0);
        assert!(output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close));
        drop(app);
        assert!(
            Instant::now() < deadline,
            "Shutdown waited for a dead owner"
        );
    }
}
