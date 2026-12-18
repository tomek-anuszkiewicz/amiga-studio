#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use common::TestContext as _;
use egui::{Event, Key, Modifiers};
use egui_kittest::{kittest::Queryable, Harness};
use exchange::commands::{
    EditRegister, HistoryCommand, HostCommand, HostObservation, HostValue, RestoreMedia,
    StudioCommand, StudioValue,
};
use exchange::inspection::{BreakpointCondition, ConditionRegister};
use exchange::machine_config::{DeviceKind, KICKSTART_ROM_SIZE};
use exchange::media::{MachineSetup, SourceImage};
use exchange::test_support::NativeFixture;
use exchange::Startup;
use gui::{EmulatorApp, ViewMode};

fn inspection_app() -> EmulatorApp {
    inspection_app_in_view(ViewMode::Developer)
}

fn inspection_app_in_view(view: ViewMode) -> EmulatorApp {
    // ADDQ.L #1,D0; MOVE.W D0,$3000; BRA.S $1000.
    let fixture = NativeFixture::default()
        .program(0x1000, &[0x52, 0x80, 0x33, 0xc0, 0, 0, 0x30, 0, 0x60, 0xf6]);
    let mut startup = Startup::default().with_native_fixture(fixture);
    startup.view = view;
    let mut app = EmulatorApp::with_startup(startup);
    if view == ViewMode::Developer {
        app.host
            .queue(HostCommand::Studio(StudioCommand::SetRegister {
                register: EditRegister::D(0),
                value: 0x112233,
            }));
        app.host.queue(HostCommand::Studio(StudioCommand::History(
            HistoryCommand::ToggleRecording,
        )));
    }
    app.studio.hex_base_addr = 0x3000;
    app.studio.disassembly_view_addr = Some(0x3000);
    app
}

fn texts(output: &egui::FullOutput) -> Vec<String> {
    fn visit(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => {
                let label = text.galley.text();
                if !matches!(label, "▶ Run" | "⏸ Pause" | "⏹ Stop")
                    && !label.contains(" • [")
                    && !label.starts_with("FPS:")
                {
                    texts.push(label.to_owned());
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| visit(s, texts)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for shape in &output.shapes {
        visit(&shape.shape, &mut texts);
    }
    texts.sort();
    texts
}

fn assert_same_text(actual: Vec<String>, expected: Vec<String>) {
    use std::collections::BTreeMap;
    let counts = |values: Vec<String>| {
        let mut map = BTreeMap::new();
        for value in values {
            *map.entry(value).or_insert(0) += 1;
        }
        map
    };
    let actual = counts(actual);
    let expected = counts(expected);
    let changed: Vec<_> = actual
        .keys()
        .chain(expected.keys())
        .filter(|key| actual.get(*key) != expected.get(*key))
        .map(|key| (key, actual.get(key), expected.get(key)))
        .collect();
    assert!(changed.is_empty(), "changed inspector text: {changed:?}");
}

#[test]
fn run_retains_inspector_text_and_rows_until_stop_then_steps_refresh() {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1920.0, 1080.0))
        .build_ui_state(
            |ui, app: &mut EmulatorApp| {
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui)
            },
            inspection_app(),
        );
    common::settle_harness(&mut harness);
    let before = texts(harness.output());
    let reply = common::idle_command(
        harness.state_mut(),
        HostCommand::Studio(StudioCommand::Inspect),
    );
    let HostValue::Studio(StudioValue::Inspection(stopped)) = reply.value.unwrap() else {
        panic!("Missing stopped inspection");
    };
    assert_eq!(stopped.cpu.d_long(0), 0x112233);
    assert_eq!(stopped.memory().read_word_debug(0x3000), 0);
    assert!(before.iter().any(|s| s == "$00112233"));
    assert!(before.iter().any(|s| s.starts_with("00003000:")));
    harness.get_by_label("▶ Run").click_accesskit();
    common::wait_harness(&mut harness, |app| app.host.status.running);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let (d0, word) = live_execution(harness.state_mut(), 0, Some(0x3000));
        if d0 != 0x112233 && word.unwrap() != 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Running loop did not change D0 and $3000: {d0:#x}, {word:?}"
        );
        common::settle_harness(&mut harness);
    }
    assert_same_text(texts(harness.output()), before.clone());
    assert_eq!(stopped.cpu.d_long(0), 0x112233);
    assert_eq!(stopped.memory().read_word_debug(0x3000), 0);
    assert!(harness.state().host.data.as_ref().unwrap().trace.is_empty());
    assert!(harness
        .state()
        .host
        .data
        .as_ref()
        .unwrap()
        .temporal
        .is_empty());

    // Raw keyboard events must not bypass disabled inspection controls.
    harness.key_press_modifiers(Modifiers::ALT, Key::T);
    harness.key_press(Key::F10);
    harness.run_steps(2);
    common::settle_harness(&mut harness);
    assert!(harness
        .state()
        .host
        .data
        .as_ref()
        .unwrap()
        .temporal
        .is_recording());
    assert!(harness.state().host.data.as_ref().unwrap().trace.is_empty());
    assert_same_text(texts(harness.output()), before.clone());

    harness.get_by_label("⏸ Pause").click_accesskit();
    harness.run_steps(2);
    common::settle_harness(&mut harness);
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    assert!(!harness.state().host.status.running);
    assert_ne!(texts(harness.output()), before);
    let cck = harness.state().host.status.cck;
    harness.get_by_label(&format!("CCK: {cck}"));
    for (key, modifiers) in [
        (Key::F10, Modifiers::NONE),
        (Key::F11, Modifiers::NONE),
        (Key::F11, Modifiers::SHIFT),
    ] {
        let previous_cck = harness.state().host.status.cck;
        harness.key_press_modifiers(modifiers, key);
        common::wait_harness(&mut harness, |app| {
            !app.host.status.running && app.host.status.cck > previous_cck
        });
        let cck = harness.state().host.status.cck;
        assert!(cck > previous_cck);
        harness.get_by_label(&format!("CCK: {cck}"));
    }
    assert!(!harness.state().host.data.as_ref().unwrap().trace.is_empty());
    assert!(!harness
        .state()
        .host
        .data
        .as_ref()
        .unwrap()
        .temporal
        .is_empty());
}

fn live_execution(
    app: &mut gui::EmulatorApp,
    data_register: usize,
    word_address: Option<u32>,
) -> (u32, Option<u16>) {
    let reply = common::idle_command(
        app,
        HostCommand::Observe(HostObservation::Execution {
            data_register,
            word_address,
        }),
    );
    assert!(reply.status.running);
    let Ok(HostValue::Execution {
        data_register,
        memory_word,
    }) = reply.value
    else {
        panic!("Missing live execution observation: {:?}", reply.value);
    };
    (data_register, memory_word)
}

#[test]
fn breakpoint_refreshes_the_first_stopped_frame_and_reset_load_invalidate_data() {
    let mut app = inspection_app();
    let saved = common::snapshot_json(&mut app);
    let mut breakpoints = common::inspect(&mut app).breakpoints;
    breakpoints.add_conditional_breakpoint(
        0x1000,
        BreakpointCondition::eq(ConditionRegister::D(0), 0x112234),
    );
    common::command(
        &mut app,
        HostCommand::Studio(StudioCommand::SetBreakpoints(breakpoints)),
    );
    let ctx = egui::Context::default();
    let render = |app: &mut EmulatorApp, events| {
        ctx.run_test_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1080.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui)
            },
        )
    };
    render(&mut app, vec![]);
    common::settle(&mut app, &ctx);
    let mut output = render(
        &mut app,
        vec![Event::Key {
            key: Key::F5,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    output.append(common::wait(&mut app, &ctx, |app| !app.host.status.running));
    assert!(!app.host.status.running);
    let stopped = app.host.data.as_ref().unwrap();
    assert_eq!(stopped.cck, app.host.status.cck);
    assert_eq!(stopped.cpu.instruction_pc(), 0x1000);
    assert_eq!(stopped.cpu.d_long(0), 0x112234);
    assert_eq!(stopped.memory().read_word_debug(0x3000), 0x2234);
    assert!(texts(&output).contains(&"$00112234".to_string()));
    assert!(app.host.data.as_ref().unwrap().trace.is_empty());
    drop(output);
    common::command(&mut app, HostCommand::Reset);
    let mut output = render(&mut app, vec![]);
    output.append(common::settle(&mut app, &ctx));
    assert!(texts(&output).contains(&"CCK: 0".to_string()));
    drop(output);
    common::command(
        &mut app,
        HostCommand::RestorePlayer {
            show_game: false,
            media: RestoreMedia::default(),
            json: saved,
            game_id: None,
            ports: [DeviceKind::Mouse, DeviceKind::Joystick],
            resume: false,
        },
    );
    let mut output = render(&mut app, vec![]);
    output.append(common::settle(&mut app, &ctx));
    assert!(texts(&output).contains(&"$00112233".to_string()));
    drop(output);

    // Restore a snapshot of a ROM boot, then Run before another paused repaint.
    // The ROM executes a tight loop at its reset vector.
    let mut rom = vec![0; KICKSTART_ROM_SIZE];
    rom[..10].copy_from_slice(&[0, 7, 0, 0, 0, 0xfc, 0, 8, 0x60, 0xfe]);
    let rom_source = SourceImage {
        name: None,
        bytes: rom.clone(),
    };
    let mut startup = Startup::default();
    startup.boot = Some(MachineSetup {
        config: Default::default(),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, false, false, false],
        rom: rom.clone(),
        disks: std::array::from_fn(|_| None),
    });
    let mut replacement = EmulatorApp::with_startup(startup);
    let replacement_json = common::snapshot_json(&mut replacement);
    drop(replacement);
    let generation = app.host.status.generation;
    app.host.queue(HostCommand::RestorePlayer {
        show_game: false,
        json: replacement_json,
        media: RestoreMedia {
            roms: vec![rom_source],
            ..Default::default()
        },
        game_id: None,
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        resume: false,
    });
    app.host.queue(HostCommand::Run);
    let mut output = render(&mut app, vec![]);
    output.append(common::settle(&mut app, &ctx));
    output.append(common::wait(&mut app, &ctx, |app| {
        app.host.status.running && app.host.status.cck > 0
    }));
    assert_eq!(app.host.status.generation, generation + 1);
    assert!(app.host.status.running);
    assert!(app.host.status.cck > 0);
    assert!(texts(&output).contains(&"CCK: 0".to_string()));
    assert!(!texts(&output).contains(&"$00112233".to_string()));
    drop(output);
    common::command(&mut app, HostCommand::Pause);
    common::wait(&mut app, &ctx, |app| !app.host.status.running);
    assert_eq!(common::read_cpu(&mut app).instruction_pc(), 0xfc0008);
    assert_eq!(common::read_memory(&mut app, 0xfc0000, 10), &rom[..10]);
}

#[test]
fn extra_layout_pass_and_game_only_startup_do_not_inspect_live_values() {
    let mut app = inspection_app();
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        )),
        time: Some(0.0),
        ..Default::default()
    };
    for _ in 0..3 {
        let _ = ctx.run_test_ui(input.clone(), |ui| {
            common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
            app.update_ui(ui)
        });
    }
    common::settle(&mut app, &ctx);
    let before = ctx.run_test_ui(input.clone(), |ui| {
        common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
        app.update_ui(ui)
    });
    let before_labels = texts(&before);
    drop(before);
    app.host.queue(HostCommand::Run);
    let output = ctx.run_test_ui(input.clone(), |ui| {
        app.update_ui(ui);
        if ui.ctx().output(|out| out.num_completed_passes) == 0 {
            ui.ctx().request_discard("repeat frozen layout");
        }
    });
    assert_eq!(output.platform_output.num_completed_passes, 2);
    let output_labels = texts(&output);
    drop(output);
    common::wait(&mut app, &ctx, |app| app.host.status.field_number >= 1);
    assert!(app.host.status.field_number >= 1);
    assert_same_text(output_labels, before_labels);

    let mut game = inspection_app_in_view(ViewMode::ScreenOnly);
    game.host.queue(HostCommand::Run);
    let ctx = egui::Context::default();
    common::wait(&mut game, &ctx, |app| {
        app.host.status.view == ViewMode::ScreenOnly
    });
    let output = ctx.run_test_ui(input, |ui| game.update_ui(ui));
    let labels = texts(&output);
    drop(output);
    assert!(!labels
        .iter()
        .any(|s| s == "CPU Registers" || s.starts_with("CCK:")));
    assert!(
        game.host.data.is_none(),
        "Game must not request inspector snapshots"
    );
    common::command(&mut game, HostCommand::Pause);
    common::wait(&mut game, &ctx, |app| !app.host.status.running);
    let rejected = common::command(&mut game, HostCommand::Studio(StudioCommand::Inspect));
    assert!(rejected.value.is_err());
    assert!(game.host.data.is_none());
    game.host.queue(HostCommand::Run);
    game.set_view_mode(ViewMode::Developer);
    let mut output = ctx.run_test_ui(egui::RawInput::default(), |ui| game.update_ui(ui));
    output.append(common::wait(&mut game, &ctx, |app| {
        app.host.status.view == ViewMode::Developer
            && !app.host.status.running
            && app.host.data.is_some()
    }));
    assert!(game.host.data.as_ref().unwrap().trace.is_empty());
    assert!(!game.host.status.running);
    assert!(texts(&output).contains(&format!("CCK: {}", game.host.status.cck)));
}

#[test]
fn outgoing_studio_remains_visible_while_its_switch_awaits_the_owner() {
    let mut app = inspection_app();
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    app.host.queue(HostCommand::Run);
    common::wait(&mut app, &ctx, |app| app.host.status.continuous_run);

    // Withhold access to the worker so this frame must render its last view.
    let frontend = app.host.frontend.take().unwrap();
    app.set_view_mode(ViewMode::ScreenOnly);
    let pending = ctx.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
    assert_eq!(app.host.status.view, ViewMode::Developer);
    let labels = texts(&pending);
    assert!(labels.iter().any(|label| label == "CPU Registers"));
    assert!(labels
        .iter()
        .any(|label| label.starts_with("Switching view")));
    drop(pending);

    app.host.frontend = Some(frontend);
    common::settle(&mut app, &ctx);
    assert_eq!(app.host.status.view, ViewMode::ScreenOnly);
    assert!(!app.host.status.running);
}

#[test]
fn run_keeps_an_open_editor_inactive_across_keyboard_input_and_resize() {
    let mut app = inspection_app();
    app.studio.active_reg_edit = Some((gui::EditRegister::D(7), "DEADBEEF".to_string()));
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1920.0, 1080.0))
        .build_ui_state(
            |ui, app: &mut EmulatorApp| {
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui)
            },
            app,
        );
    common::settle_harness(&mut harness);
    harness.key_press(Key::F5);
    harness.run_steps(2);
    common::settle_harness(&mut harness);
    assert!(!harness.state().host.status.running);
    assert_eq!(common::read_cpu(harness.state_mut()).d_long(7), 0);
    harness.get_by_label("▶ Run").click_accesskit();
    harness.run_steps(2);
    common::settle_harness(&mut harness);
    assert!(harness.state().host.status.running);
    harness.key_press(Key::Enter);
    harness.set_size(egui::vec2(1280.0, 720.0));
    harness.run_steps(2);
    common::settle_harness(&mut harness);
    assert_eq!(live_execution(harness.state_mut(), 7, None), (0, None));
    assert_eq!(
        harness.state().studio.active_reg_edit.as_ref().unwrap().1,
        "DEADBEEF"
    );
    assert_eq!(harness.state().studio.hex_base_addr, 0x3000);
    assert_eq!(harness.state().studio.disassembly_view_addr, Some(0x3000));
    harness.get_by_label("$00112233");
    assert!(harness.state().host.data.as_ref().unwrap().trace.is_empty());
}

#[test]
fn a_delayed_inspection_cannot_reappear_after_two_view_switches() {
    use std::time::{Duration, Instant};

    let mut app = inspection_app();
    let ctx = egui::Context::default();
    let startup_generation = app.host.status.generation;
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.host.status.generation == startup_generation {
        let _ = ctx.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
        assert!(Instant::now() < deadline, "Missing initial owner status");
        std::thread::yield_now();
    }
    assert!(
        app.host.data.is_none(),
        "The first inspection still belongs to the worker"
    );
    let initial = app.host.status;

    // Keep the first inspection reply in the mailbox while the same owner
    // executes one CCK. Neither this loop nor the next two requests polls it.
    let deadline = Instant::now() + Duration::from_secs(10);
    let commands = &mut app.host.frontend.as_mut().unwrap().commands;
    while commands
        .try_send(initial.request(u64::MAX, HostCommand::Studio(StudioCommand::StepCck)))
        .is_err()
    {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.set_view_mode(ViewMode::ScreenOnly);
    app.set_view_mode(ViewMode::Developer);

    let _ = ctx.run_test_ui(egui::RawInput::default(), |ui| app.update_ui(ui));
    assert!(app
        .host
        .data
        .as_ref()
        .is_none_or(|data| data.cck != initial.cck));
    common::settle(&mut app, &ctx);
    assert_eq!(app.host.status.generation, initial.generation);
    assert_eq!(app.host.status.view_epoch, initial.view_epoch + 2);
    assert_eq!(app.host.status.cck, initial.cck + 1);
    assert_eq!(app.host.data.as_ref().unwrap().cck, initial.cck + 1);
}
