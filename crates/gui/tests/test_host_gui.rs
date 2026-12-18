#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{Context, RawInput, ViewportCommand, ViewportEvent, ViewportId};
use exchange::commands::{HostCommand, HostObservation, RestoreMedia, StudioCommand};
use exchange::host_runtime::ExecutionGate;
use exchange::inspection::BreakpointManager;
use exchange::rtc_battery::RtcBattery;
use exchange::test_support::NativeFixture;
use exchange::Startup;
use gui::EmulatorApp;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[test]
fn fatal_diagnostic_cancels_gui_commands_and_allows_closing_without_owner_reply() {
    for command in [
        HostCommand::Studio(StudioCommand::StepInstruction),
        HostCommand::Run,
    ] {
        let fixture = NativeFixture::default()
            .program(0x1000, &[0x4e, 0x71, 0x60, 0xfc])
            .fail_instruction_read();
        let mut app = common::app_with_fixture(fixture);
        let context = Context::default();
        common::settle(&mut app, &context);
        app.host.queue(command);
        app.host
            .queue(HostCommand::Studio(StudioCommand::StepField));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let _ = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
            if app.file_error.as_deref() == Some("Injected internal invariant for GUI shutdown") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Fatal diagnostic did not reach the GUI"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(app.host.is_idle(), "Queued commands survived the failure");
        assert!(!app.host.status.running);
        let cck = app.host.status.cck;
        for command in [HostCommand::Run, HostCommand::Reset] {
            app.host.queue(command);
            let _ = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
            assert!(app.host.is_idle());
            assert_eq!(app.host.status.cck, cck);
        }
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(ViewportEvent::Close);
        let output = context.run_test_ui(input, |ui| app.update_ui(ui));
        assert!(output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close));
    }
}

#[derive(Default)]
struct Storage(HashMap<String, String>);

impl eframe::Storage for Storage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

#[test]
fn closing_waits_for_owner_shutdown_and_persists_its_final_battery() {
    let mut startup = Startup::default();
    startup.battery = RtcBattery {
        offset_seconds: -777,
    };
    let mut app = EmulatorApp::with_startup(startup);
    let context = Context::default();
    common::settle(&mut app, &context);
    let mut input = RawInput::default();
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    let requested = context.run_test_ui(input, |ui| app.update_ui(ui));
    assert!(requested.viewport_output[&ViewportId::ROOT]
        .commands
        .contains(&ViewportCommand::CancelClose));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
        if output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Close did not receive a shutdown acknowledgement"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.host.status.shutdown);
    assert_eq!(app.host.status.battery.offset_seconds, -777);
    let mut storage = Storage::default();
    eframe::App::save(&mut app, &mut storage);
    let battery: RtcBattery = eframe::get_value(&storage, "rtc_battery").unwrap();
    assert_eq!(battery.offset_seconds, -777);
}

#[test]
fn worker_notifications_deliver_initial_and_stepped_video_without_gui_polling() {
    for _ in 0..8 {
        let (context, wake) = repaint_only();
        const UTC: i64 = 10_000;
        let mut startup = Startup::default();
        startup.utc = UTC;
        let startup =
            startup.with_native_fixture(NativeFixture::default().program(0x1000, &[0x60, 0xfe]));
        let mut app = EmulatorApp::with_startup_and_utc(startup, || UTC);
        wait_for_repaint(&mut app, &context, &wake, |app| {
            app.host.is_idle() && app.host.presented.is_some() && app.host.data.is_some()
        });
        let previous = app.host.presented.unwrap();
        assert_eq!(previous.cck, 0);
        assert!(previous.request_id.is_some());

        app.host.queue(HostCommand::Studio(StudioCommand::StepCck));
        context.request_repaint();
        wait_for_repaint(&mut app, &context, &wake, |app| {
            app.host.is_idle() && app.host.presented != Some(previous)
        });
        let stepped = app.host.presented.unwrap();
        assert_eq!(stepped.cck, previous.cck + 1);
        assert_eq!(stepped.cck, app.host.status.cck);
        assert_eq!(stepped.generation, previous.generation);
        assert_eq!(stepped.view_epoch, previous.view_epoch);
        assert_eq!(stepped.publication, previous.publication + 1);
        assert_ne!(stepped.request_id, previous.request_id);
        assert!(!stepped.complete);
        let _ = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
        assert!(app.host.is_idle());
        assert_eq!(app.host.presented, Some(stepped));
    }
}

#[test]
fn owner_breakpoint_refreshes_studio_after_run_reply_without_another_command() {
    let gate = ExecutionGate::closed();
    let mut startup = Startup::default();
    startup.execution_gate = Some(gate.clone());
    let mut app = EmulatorApp::with_startup(startup.with_native_fixture(
        NativeFixture::default().program(0x1000, &[0x70, 0x01, 0x70, 0x02, 0x60, 0xfe]),
    ));
    let (context, wake) = repaint_only();
    wait_for_repaint(&mut app, &context, &wake, |app| {
        app.host.is_idle() && app.host.data.is_some()
    });

    let mut breakpoints = BreakpointManager::default();
    breakpoints.add_pc_breakpoint(0x1002);
    app.host
        .queue(HostCommand::Studio(StudioCommand::SetBreakpoints(
            breakpoints,
        )));
    context.request_repaint();
    wait_for_repaint(&mut app, &context, &wake, |app| app.host.is_idle());
    app.host.queue(HostCommand::Run);
    context.request_repaint();
    wait_for_repaint(&mut app, &context, &wake, |app| {
        app.host.is_idle() && app.host.status.continuous_run
    });
    assert_eq!(app.host.status.cck, 0);
    let frozen = app.host.data.as_ref().unwrap();
    assert_eq!(frozen.cpu.instruction_pc(), 0x1000);
    assert_eq!(frozen.cpu.d_long(0), 0);

    gate.open();
    wait_for_repaint(&mut app, &context, &wake, |app| {
        app.host.is_idle()
            && !app.host.status.running
            && app.host.status.cck > 0
            && app
                .host
                .presented
                .is_some_and(|frame| frame.cck == app.host.status.cck)
    });
    let stopped = app.host.data.as_ref().unwrap();
    assert_eq!(stopped.cpu.instruction_pc(), 0x1002);
    assert_eq!(stopped.cpu.d_long(0), 1);
}

#[test]
fn first_draw_after_queued_fields_uses_the_newest_picture() {
    let gate = ExecutionGate::closed();
    let mut startup = Startup::default();
    startup.view = gui::ViewMode::ScreenOnly;
    startup.execution_gate = Some(gate.clone());
    let mut app = EmulatorApp::with_startup(
        startup.with_native_fixture(NativeFixture::default().program(0x1000, &[0x60, 0xfe])),
    );
    let (context, wake) = repaint_only();
    wait_for_repaint(&mut app, &context, &wake, |app| {
        app.host.is_idle() && app.host.presented.is_some()
    });
    let initial = app.host.presented.unwrap();

    app.host.queue(HostCommand::Run);
    context.request_repaint();
    wait_for_repaint(&mut app, &context, &wake, |app| {
        app.host.is_idle() && app.host.status.continuous_run
    });
    assert_eq!(app.host.presented, Some(initial));
    gate.open();

    // Sample guest progress through an ordinary reply while withholding GUI draws.
    let deadline = Instant::now() + Duration::from_secs(10);
    let queued = loop {
        let reply = common::idle_command(
            &mut app,
            HostCommand::Observe(HostObservation::Execution {
                data_register: 0,
                word_address: None,
            }),
        );
        assert!(reply.value.is_ok());
        if reply.status.field_number >= initial.field_number + 5 {
            break reply.status;
        }
        assert!(Instant::now() < deadline, "Guest fields stopped advancing");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(queued.publication, initial.publication + 2);
    assert_eq!(app.host.presented, Some(initial));

    let drawing = context.run_test_ui(RawInput::default(), |ui| {
        app.update_ui(ui);
        if ui.ctx().output(|output| output.num_completed_passes == 0) {
            ui.ctx().request_discard("Repeat Game layout");
        }
    });
    assert_eq!(drawing.platform_output.num_completed_passes, 2);
    let presented = app.host.presented.unwrap();
    assert_eq!(presented.generation, initial.generation);
    assert_eq!(presented.view_epoch, initial.view_epoch);
    assert_eq!(presented.publication, queued.publication);
    assert_eq!(presented.request_id, None);
    assert!(presented.field_number < queued.field_number);
    let size = [presented.width, presented.height];
    assert_eq!(
        common::texture_updates(&drawing.textures_delta)
            .filter(|(_, delta)| delta.image.resolution() == size)
            .count(),
        1,
        "Only the selected picture should reach the texture"
    );
}

#[test]
fn accepting_a_running_restore_draws_its_exact_saved_raster() {
    let program = NativeFixture::default().program(0x1000, &[0x60, 0xfe]);
    let mut source = common::app_with_fixture(program.picture_color(0xff3d6aa9));
    let source_context = Context::default();
    common::settle(&mut source, &source_context);
    source
        .host
        .queue(HostCommand::Studio(StudioCommand::StepCck));
    common::settle(&mut source, &source_context);
    let saved_cck = source.host.status.cck;
    assert_eq!(saved_cck, 1);
    let saved = common::snapshot_json(&mut source);
    drop(source);

    let mut startup = Startup::default();
    startup.view = gui::ViewMode::ScreenOnly;
    startup.execution_gate = Some(ExecutionGate::closed());
    let fixture = NativeFixture::default()
        .program(0x1000, &[0x60, 0xfe])
        .picture_color(0xffaa632e);
    let mut app = EmulatorApp::with_startup(startup.with_native_fixture(fixture));
    let context = Context::default();
    let initial_draw = common::settle(&mut app, &context);
    let initial = app.host.presented.unwrap();
    let size = [initial.width, initial.height];
    let mut capture = common::ScreenCapture::new(size);
    capture.apply(&initial_draw);
    assert_eq!(
        capture.pixels.last(),
        Some(&egui::Color32::from_rgb(0xaa, 0x63, 0x2e))
    );
    drop(initial_draw);

    app.host.queue(HostCommand::RestorePlayer {
        show_game: false,
        json: saved,
        media: RestoreMedia::default(),
        game_id: None,
        ports: app.host.status.ports,
        resume: true,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
        capture.apply(&output);
        if app.host.status.generation != initial.generation {
            assert!(app.host.status.running);
            assert_eq!(app.host.status.cck, saved_cck);
            let restored = app.host.presented.unwrap();
            assert_eq!(restored.generation, app.host.status.generation);
            assert_eq!(restored.cck, saved_cck);
            assert!(restored.request_id.is_some());
            assert_eq!(
                capture.pixels.last(),
                Some(&egui::Color32::from_rgb(0x3d, 0x6a, 0xa9))
            );
            break;
        }
        assert_eq!(app.host.presented, Some(initial));
        assert!(Instant::now() < deadline, "Restore never reached the GUI");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn repaint_only() -> (Context, async_channel::Receiver<()>) {
    let context = Context::default();
    let (request_wake, wake) = async_channel::bounded(1);
    request_wake.try_send(()).unwrap();
    context.set_request_repaint_callback(move |_| {
        let _ = request_wake.try_send(());
    });
    (context, wake)
}

fn wait_for_repaint(
    app: &mut EmulatorApp,
    context: &Context,
    wake: &async_channel::Receiver<()>,
    ready: impl Fn(&EmulatorApp) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if wake.try_recv().is_ok() {
            let _ = context.run_test_ui(RawInput::default(), |ui| app.update_ui(ui));
        }
        if ready(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "An owner notification was lost: {:?}, {:?}",
            app.host.status,
            app.file_error,
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
