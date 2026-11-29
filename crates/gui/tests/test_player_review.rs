#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
#[path = "common/disk_dma.rs"]
mod disk_dma;
use common::TestContext as _;
use egui_kittest::{kittest::Queryable, Harness};
use gui::host_commands::HostCommand;
use gui::player::PlayerScreen;
use gui::player_config::InputSource;
use gui::{EmulatorApp, ViewMode};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.agent/tmp/player-review")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&path).unwrap();
    path
}
fn rom(marker: u8) -> Vec<u8> {
    let mut bytes = vec![0; 262144];
    bytes[..4].copy_from_slice(&0x70000u32.to_be_bytes());
    bytes[4..8].copy_from_slice(&0xfc0100u32.to_be_bytes());
    bytes[0x100..0x102].copy_from_slice(&[0x60, 0xfe]);
    bytes[0x200] = marker;
    bytes
}
fn started(root: &Path) -> EmulatorApp {
    let rom_path = root.join("kick.rom");
    std::fs::write(&rom_path, rom(0x11)).unwrap();
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = "Review game".into();
    let game = if root.join(&draft.name).exists() {
        gui::game_library::GameLibrary::discover(root)
            .unwrap()
            .games
            .remove(0)
    } else {
        draft.save(root, [true; 4]).unwrap().game
    };
    let mut app = EmulatorApp::default();
    app.player.library_root = Some(root.to_path_buf());
    app.player.catalog.configurations[0].launch.rom = "kick.rom".into();
    app.start_library_game(game, None, false);
    common::settle(&mut app, &egui::Context::default());
    common::command(&mut app, HostCommand::Pause);
    common::wait(&mut app, &egui::Context::default(), |app| {
        !app.host.status.running
    });
    app
}
fn harness(app: EmulatorApp) -> Harness<'static, EmulatorApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, app: &mut EmulatorApp| {
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui);
            },
            app,
        );
    common::settle_harness(&mut harness);
    harness
}
#[test]
fn returning_from_configuration_applies_new_host_bindings_without_replacing_hardware() {
    use gui::input_mapping::GamepadSample;

    let root = root();
    let mut app = started(&root);
    let ctx = egui::Context::default();
    app.navigate_player(PlayerScreen::Configuration);
    common::settle(&mut app, &ctx);
    let before = common::snapshot(&mut app);
    app.player
        .active_configuration
        .as_mut()
        .unwrap()
        .controls
        .ports[1]
        .source = InputSource::Gamepad {
        identity: "old".into(),
        mapping: "arrows".into(),
    };
    let edited = &mut app.player.editor.as_mut().unwrap().catalog.configurations[0];
    edited.controls.ports[1].source = InputSource::Gamepad {
        identity: "new".into(),
        mapping: "arrows".into(),
    };
    edited.controls.host.keyboard = vec![(0x20.into(), 0x21)];
    edited.controls.host.frontend.release = "F3".into();
    edited.controls.host.mouse_sensitivity = 1.5;
    edited.launch.preset = config::A500Preset::ExpandedPowerUser;
    let sender = app.host.runtime.as_ref().unwrap().input_sender();
    common::wait(&mut app, &ctx, |app| {
        if app.player.gamepads.iter().any(|pad| pad.identity == "new") {
            return true;
        }
        sender.try_gamepads(
            vec![GamepadSample {
                identity: "new".into(),
                name: "Reconnected controller".into(),
                axes: vec![0.0; 2],
                buttons: vec![false; 16],
            }],
            app.host.status.generation,
            true,
        );
        false
    });
    app.save_configuration_edit();
    common::wait(&mut app, &ctx, |app| {
        app.player.editor.is_none() && app.player.screen == PlayerScreen::Session
    });
    app.navigate_player(PlayerScreen::Session);
    let active = app.player.active_configuration.as_ref().unwrap();
    assert!(
        matches!(&active.controls.ports[1].source,InputSource::Gamepad{identity,..} if identity=="new")
    );
    assert_eq!(active.controls.host.keyboard, vec![(0x20.into(), 0x21)]);
    assert_eq!(active.controls.host.frontend.release, "F3");
    assert_eq!(active.controls.host.mouse_sensitivity, 1.5);
    assert_eq!(active.launch.preset, config::A500Preset::Standard1Mb);
    common::settle(&mut app, &ctx);
    assert_eq!(common::snapshot(&mut app), before);
}

#[test]
fn imported_save_uses_active_identity_and_current_controls_in_developer_studio() {
    let root = root();
    let mut app = started(&root);
    let saved = common::snapshot_json(&mut app);
    let original = common::snapshot(&mut app);
    let path = root.join("progress.json");
    std::fs::write(&path, &saved).unwrap();
    app.navigate_player(PlayerScreen::Configuration);
    common::settle(&mut app, &egui::Context::default());
    let draft = &mut app.player.editor.as_mut().unwrap().catalog;
    draft.configurations[0].controls.ports.swap(0, 1);
    draft.configurations[0].controls.host.keyboard = vec![(0x20.into(), 0x21)];
    draft
        .configurations
        .push(gui::player_config::NamedConfiguration {
            id: "future".into(),
            ..Default::default()
        });
    draft.selected = "future".into();
    app.save_configuration_edit();
    common::settle(&mut app, &egui::Context::default());
    app.set_view_mode(ViewMode::Developer);
    common::settle(&mut app, &egui::Context::default());
    let controls = app
        .player
        .active_configuration
        .as_ref()
        .unwrap()
        .controls
        .clone();
    app.load_state_file(&path);
    common::settle(&mut app, &egui::Context::default());
    assert!(app.file_error.is_none(), "{:?}", app.file_error);
    assert_eq!(
        app.player.active_configuration.as_ref().unwrap().id,
        "standard"
    );
    assert_eq!(
        app.player.active_configuration.as_ref().unwrap().controls,
        controls
    );
    assert_eq!(
        app.host.status.ports,
        [
            save_state::launch::DeviceKind::Joystick,
            save_state::launch::DeviceKind::Mouse
        ]
    );
    let restored = common::snapshot(&mut app);
    assert_eq!(restored.cpu, original.cpu);
    assert_eq!(restored.cck, original.cck);
    assert_eq!(restored.physical_memory, original.physical_memory);
    assert_eq!(restored.floppy, original.floppy);
}

#[test]
fn gamepad_save_preserves_capture_generation_and_held_contacts() {
    use gui::host_input::HostInputEvent;
    use gui::input_mapping::GamepadSample;
    use gui::player_config::{FrontendAction, GamepadShortcut};
    let root = root();
    let mut app = started(&root);
    let ctx = egui::Context::default();
    let sender = app.host.runtime.as_ref().unwrap().input_sender();
    let sample = |generation, buttons: Vec<bool>, axis: f32| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !sender.try_gamepads(
            vec![GamepadSample {
                identity: "save-pad".into(),
                name: "Save controller".into(),
                axes: vec![axis, 0.0],
                buttons: buttons.clone(),
            }],
            generation,
            true,
        ) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    };
    sample(app.host.status.generation, vec![false; 16], 0.0);
    app.navigate_player(PlayerScreen::Configuration);
    common::wait(&mut app, &ctx, |app| {
        app.player
            .gamepads
            .iter()
            .any(|pad| pad.identity == "save-pad")
    });
    let controls = &mut app.player.editor.as_mut().unwrap().catalog.configurations[0].controls;
    controls.ports[1].source = InputSource::Gamepad {
        identity: "save-pad".into(),
        mapping: "arrows".into(),
    };
    controls.host.gamepad_shortcuts.push(GamepadShortcut {
        identity: "save-pad".into(),
        button: 9,
        action: FrontendAction::Save,
    });
    controls.host.gamepad_shortcuts.push(GamepadShortcut {
        identity: "save-pad".into(),
        button: 8,
        action: FrontendAction::Release,
    });
    app.save_configuration_edit();
    // The input mailbox can still need a retry after the owner replies.
    common::wait(&mut app, &ctx, |app| {
        app.player.editor.is_none() || app.file_error.is_some()
    });
    assert!(
        app.player.editor.is_none(),
        "Configuration save left the editor open: {:?}. File error: {:?}",
        app.player.editor,
        app.file_error
    );
    common::command(&mut app, HostCommand::Run);
    common::wait(&mut app, &ctx, |app| app.host.status.running);
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("game-screen-input")));
    app.player.captured = true;
    common::settle(&mut app, &ctx);
    let generation = app.host.status.generation;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !sender.set_enabled(true, true, true) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let activation = app.host.status.input_deliveries;
    common::wait(&mut app, &ctx, |app| {
        app.host.status.input_deliveries >= activation + 2
    });
    sample(generation, vec![false; 16], 0.0);
    let mut held = vec![false; 16];
    held[0] = true;
    sample(generation, held.clone(), 1.0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !sender.try_host_event(
        HostInputEvent::MouseButtons {
            port: 0,
            left: true,
            right: true,
            middle: false,
        },
        generation,
    ) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let deliveries = app.host.status.input_deliveries;
    common::wait(&mut app, &ctx, |app| {
        app.host.status.input_deliveries >= deliveries + 2
    });
    assert!(app.player.captured);
    let before = common::observe_input(&mut app, None);
    assert!(
        before.fire1_pressed[0],
        "mouse input must be held before Save"
    );
    assert!(
        before.fire1_pressed[1],
        "joystick input must be held before Save"
    );
    let previous_saves = app.player.saves.len();
    held[9] = true;
    sample(generation, held.clone(), 1.0);
    common::wait(&mut app, &ctx, |app| {
        !app.player.busy && app.player.saves.len() == previous_saves + 1
    });
    assert!(app.player.captured);
    assert!(app.host.status.running);
    assert_eq!(app.host.status.generation, generation);
    assert!(app.player.saves[0].quicksave);
    let save_path = &app.player.saves[0].path;
    let selected = std::fs::read_to_string(save_path.with_file_name("quicksave.txt"))
        .expect("Controller Quick save did not publish a designation");
    assert_eq!(
        selected.trim(),
        save_path.file_name().unwrap().to_str().unwrap(),
        "The quicksave must point to the new save"
    );
    let json = std::fs::read_to_string(save_path).unwrap();
    let saved = save_state::SaveState::from_json(&json).unwrap();
    assert!(saved.game_ports().fire1_port1());
    assert!(saved.game_ports().fire1_port2());
    assert_ne!(saved.game_ports().pins.direction_pins[1], 0xf);
    held[9] = false;
    sample(generation, held.clone(), 1.0);
    held[8] = true;
    sample(generation, held, 1.0);
    common::wait(&mut app, &ctx, |app| !app.player.captured);
    assert_eq!(app.host.status.generation, generation);
}
#[test]
fn editing_native_rom_reference_does_not_boot_cached_previous_rom() {
    let root = root();
    let mut app = EmulatorApp::default();
    let path = root.join("new.rom");
    std::fs::write(&path, rom(0x22)).unwrap();
    let prior = root.join("prior.rom");
    std::fs::write(&prior, rom(0x11)).unwrap();
    app.supply_restore_kickstart(&prior).unwrap();
    app.player.library_root = Some(root);
    app.player.catalog.configurations[0].launch.rom = "new.rom".into();
    app.start_manual();
    common::settle(&mut app, &egui::Context::default());
    common::command(&mut app, HostCommand::Pause);
    common::wait(&mut app, &egui::Context::default(), |app| {
        !app.host.status.running
    });
    assert_eq!(common::read_memory(&mut app, 0xfc0200, 1), [0x22]);
}
#[test]
fn library_start_replaces_an_active_session_after_one_click() {
    let root = root();
    let mut app = started(&root);
    app.player.selected_game = app
        .player
        .active_game
        .as_ref()
        .map(|game| game.manifest.id.clone());
    app.navigate_player(PlayerScreen::Library);
    let mut h = harness(app);
    common::wait_harness(&mut h, |app| app.player.library.games.len() == 1);
    let generation = h.state().host.status.generation;
    h.get_by_label("Start game").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.query_by_label("Replace current session?").is_none());
}
#[test]
fn durable_quicksave_loads_current_library_disk_with_the_button_after_reopening() {
    let root = root();
    let original_path = root.join("Original.adf");
    let original = vec![0x11; 901_120];
    std::fs::write(&original_path, &original).unwrap();
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = "Review game".into();
    assert!(draft.add_disks(&[original_path.clone()]).is_empty());
    let choice = draft.startup_choices().next().unwrap().0;
    draft.select_startup_disk(0, Some(choice));
    let game = draft.save(&root, [true; 4]).unwrap().game;
    let disk_path = game
        .directory
        .join("disks")
        .join(&game.manifest.disks[0].filename);
    let mut app = started(&root);
    common::edit_fixture(
        &mut app,
        HostCommand::WriteMemory {
            address: 0xc00100,
            bytes: vec![0xca, 0xfe],
            restart_instruction: false,
        },
    );
    let mut h = harness(app);
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| {
        !app.player.busy && !app.player.saves.is_empty()
    });
    let save_path = h.state().player.saves[0].path.clone();
    let save_bytes = std::fs::read(&save_path).unwrap();
    drop(h);
    let mut current = original.clone();
    current[512..1024].fill(0x44);
    std::fs::write(&disk_path, &current).unwrap();
    let app = started(&root);
    assert!(!app.host.status.has_quicksave);
    let mut h = harness(app);
    common::settle_harness(&mut h);
    let generation = h.state().host.status.generation;
    h.get_by_label("Quick load").click_accesskit();
    common::wait_harness(&mut h, |app| {
        app.host.status.running && app.host.status.generation > generation
    });
    assert!(h.query_by_label("Replace session").is_none());
    common::command(h.state_mut(), HostCommand::Pause);
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(
        common::read_memory(h.state_mut(), 0xc00100, 2),
        [0xca, 0xfe]
    );
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert_eq!(h.state().player.mounted, game.manifest.mounted);
    let snapshot = common::snapshot(h.state_mut());
    assert_eq!(
        snapshot.floppy.drives[0].tracks_match_adf(&current),
        Some(true)
    );
    assert_eq!(
        snapshot.floppy.drives[0].tracks_match_adf(&original),
        Some(false)
    );
    assert!(h.state().host.status.drives[0].read_only);
    assert_eq!(disk_dma::read_sector(h.state_mut(), 0, 1), [0x44; 512]);
    assert_eq!(std::fs::read(disk_path).unwrap(), current);
    assert_eq!(std::fs::read(original_path).unwrap(), original);
    assert_eq!(std::fs::read(save_path).unwrap(), save_bytes);
}
#[test]
fn focused_host_text_prevents_frontend_shortcuts() {
    let mut app = EmulatorApp::default();
    let ctx = egui::Context::default();
    common::settle(&mut app, &ctx);
    let mut text = String::new();
    for key in [
        egui::Key::F5,
        egui::Key::F6,
        egui::Key::F9,
        egui::Key::F2,
        egui::Key::F12,
    ] {
        let _ = ctx.run_test_ui(egui::RawInput::default(), |ui| {
            egui::Window::new("Host editor").show(ui.ctx(), |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(egui::Id::unique("host-editor")))
                    .request_focus();
            });
            app.update_ui(ui);
        });
        let _ = ctx.run_test_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                egui::Window::new("Host editor").show(ui.ctx(), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut text).id(egui::Id::unique("host-editor")),
                    )
                    .request_focus();
                });
                common::keyboard::inject_taps(ui.ctx(), app.host.status.generation);
                app.update_ui(ui);
            },
        );
        common::settle(&mut app, &ctx);
        assert!(!app.host.status.running, "{key:?} escaped host text focus");
        assert_eq!(app.view_mode, ViewMode::Developer);
        assert!(!app.host.status.has_quicksave);
        assert!(app.file_error.is_none());
    }
}

#[test]
fn manual_start_uses_the_selected_kickstart_after_one_click() {
    let root = root();
    let mut app = started(&root);
    let path = root.join("replacement.rom");
    std::fs::write(&path, rom(0x22)).unwrap();
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&path).unwrap();
    let mut h = harness(app);
    common::choose_manual_kickstart(&mut h, "replacement.rom");
    let generation = h.state().host.status.generation;
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x11]);
    h.get_by_label("Start").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.query_by_label("Replace current session?").is_none());
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x22]);
}
