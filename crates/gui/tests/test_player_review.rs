#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::panic)]
mod common;
#[path = "common/library_save.rs"]
mod library_save;
use common::TestContext as _;
use egui_kittest::{
    kittest::{NodeT, Queryable},
    Harness,
};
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
    app.player.desktop.library_root = Some(root.to_path_buf());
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
fn local_save_uses_active_identity_and_current_controls() {
    let root = root();
    let mut app = started(&root);
    let foreign_game = common::empty_library_game(&root, "Foreign game");
    let active_game = app.player.desktop.active_game.clone().unwrap();
    let saved = common::snapshot_json(&mut app);
    let original = common::snapshot(&mut app);
    let path = gui::game_library::persist_save(&active_game, &saved).unwrap();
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
    let before = common::observe_save(&mut app);
    let status = app.host.status;
    for game_id in [None, Some(foreign_game.manifest.id)] {
        let mut rejected = save_state::SaveState::from_json(&saved).unwrap();
        rejected.header.association.game_id = game_id;
        let rejected_path = path.with_file_name("rejected.json");
        let bytes = rejected.to_json().unwrap();
        std::fs::write(&rejected_path, &bytes).unwrap();
        app.start_library_game(active_game.clone(), Some(rejected_path.clone()), false);
        common::settle(&mut app, &egui::Context::default());
        assert_eq!(
            app.file_error.as_deref().unwrap(),
            format!(
                "Could not load save: {}: Incompatible save: Save belongs to another game",
                rejected_path.display()
            )
        );
        assert_eq!(app.host.status.generation, status.generation);
        assert_eq!(app.host.status.running, status.running);
        let after = common::observe_save(&mut app);
        assert_eq!(after.state, before.state);
        assert_eq!(after.header.association, before.header.association);
        assert_eq!(std::fs::read_to_string(rejected_path).unwrap(), bytes);
    }
    app.start_library_game(active_game, Some(path.clone()), false);
    common::settle(&mut app, &egui::Context::default());
    assert!(app.file_error.is_none(), "{:?}", app.file_error);
    assert_eq!(app.host.status.generation, status.generation + 1);
    assert!(app.host.status.running);
    assert_eq!(std::fs::read_to_string(path).unwrap(), saved);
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
    common::command(&mut app, HostCommand::Pause).value.unwrap();
    common::wait(&mut app, &egui::Context::default(), |app| {
        !app.host.status.running
    });
    let restored = common::snapshot(&mut app);
    assert!(restored.cck >= original.cck);
    assert_eq!(restored.cpu.d_long(7), original.cpu.d_long(7));
    assert!(
        restored.physical_memory.storage() == original.physical_memory.storage(),
        "Resuming the local save must preserve the captured RAM banks and Kickstart bytes"
    );
    assert!(restored.floppy.drives == original.floppy.drives);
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
    let previous_saves = app.player.desktop.saves.len();
    held[9] = true;
    sample(generation, held.clone(), 1.0);
    common::wait(&mut app, &ctx, |app| {
        !app.player.busy && app.player.desktop.saves.len() == previous_saves + 1
    });
    assert!(app.player.captured);
    assert!(app.host.status.running);
    assert_eq!(app.host.status.generation, generation);
    assert!(app.player.desktop.saves[0].quicksave);
    let save_path = &app.player.desktop.saves[0].path;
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
    let game = common::empty_library_game(&root, "New firmware");
    app.player.desktop.library_root = Some(root);
    app.player.catalog.configurations[0].launch.rom = "new.rom".into();
    app.start_library_game(game, None, true);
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
    app.player.desktop.selected_game = app
        .player
        .desktop
        .active_game
        .as_ref()
        .map(|game| game.manifest.id.clone());
    app.navigate_player(PlayerScreen::Library);
    let mut h = harness(app);
    common::wait_harness(&mut h, |app| app.player.desktop.library.games.len() == 1);
    let generation = h.state().host.status.generation;
    h.get_by_label("Start game").click_accesskit();
    common::wait_harness(&mut h, |app| app.host.status.running);
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.query_by_label("Replace current session?").is_none());
}
#[test]
fn reopening_a_library_game_shows_its_saves_and_designated_quicksave() {
    const EXPECTED: [&str; 4] = [
        "Quicksave",
        "Designated save",
        "Newer ordinary save",
        "Older ordinary save",
    ];

    let root = tempfile::tempdir().unwrap();
    let disk = root.path().join("Original.adf");
    std::fs::write(&disk, vec![0x11; 901_120]).unwrap();
    let mut draft = gui::library_edit::GameDraft::new("standard".into());
    draft.name = "Review game".into();
    assert!(draft.add_disks(&[disk]).is_empty());
    let game = draft.save(root.path(), [true; 4]).unwrap().game;
    assert_eq!(game.manifest.disks.len(), 1);
    let mut save = library_save::prepared_save(&game.manifest.id, rom(0x11), 0);
    save.header.screenshot_png.clear();
    save.header.timestamp = 20;
    save.header.description = Some("Designated save".into());
    gui::game_library::persist_quicksave(&game, &save.to_json().unwrap()).unwrap();
    for (timestamp, description) in [(10, "Older ordinary save"), (30, "Newer ordinary save")] {
        save.header.timestamp = timestamp;
        save.header.description = Some(description.into());
        gui::game_library::persist_save(&game, &save.to_json().unwrap()).unwrap();
    }

    let h = harness(started(root.path()));
    let labels: Vec<_> = h
        .query_all_by(|node| {
            // Selectable labels may also have text-run children with the same value.
            node.role() == egui::accesskit::Role::Label
                && !node.is_hidden()
                && node
                    .value()
                    .is_some_and(|text| EXPECTED.contains(&text.as_str()))
        })
        .map(|node| node.accesskit_node())
        .collect();
    assert_eq!(
        labels
            .iter()
            .filter_map(|node| node.value())
            .collect::<Vec<_>>(),
        EXPECTED
    );
    let quicksave_row = labels[0].parent_id().unwrap();
    assert_eq!(labels[1].parent_id(), Some(quicksave_row));
    assert_ne!(labels[2].parent_id(), Some(quicksave_row));
    assert_ne!(labels[3].parent_id(), Some(quicksave_row));
    let quick_load = h.get_by_label("Quick load").accesskit_node();
    assert!(!quick_load.is_hidden() && !quick_load.is_disabled());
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
fn library_replacement_uses_the_saved_kickstart_after_one_click() {
    let root = root();
    let mut app = started(&root);
    let path = root.join("replacement.rom");
    std::fs::write(&path, rom(0x22)).unwrap();
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&path).unwrap();
    let mut h = harness(app);
    common::choose_profile_kickstart(&mut h, "replacement.rom");
    h.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut h);
    let generation = h.state().host.status.generation;
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x11]);
    common::launch_library_game(&mut h, "Review game");
    assert_eq!(h.state().host.status.generation, generation + 1);
    assert!(h.query_by_label("Replace current session?").is_none());
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    assert_eq!(common::read_memory(h.state_mut(), 0xfc0200, 1), [0x22]);
}
