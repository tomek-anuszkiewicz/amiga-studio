#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
use egui::accesskit::Role;
use egui_kittest::{kittest::Queryable, Harness};
use gui::file_actions::{FileDialogMode, FilePicker};
use gui::host_commands::{HostCommand, StudioCommand};
use gui::player::PlayerScreen;
use gui::EmulatorApp;

#[test]
fn native_add_kickstart_picker_can_cancel_then_import() {
    let library = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("boot.rom");
    let rom = boot_rom();
    std::fs::write(&path, &rom).unwrap();

    let (picker_calls, calls) = async_channel::bounded(2);
    let mut selections = [None, Some(path.clone())].into_iter();
    let creation = eframe::CreationContext::_new_kittest(egui::Context::default());
    let picker = FilePicker::new(move |_, mode| {
        assert_eq!(mode, FileDialogMode::Single);
        picker_calls.try_send(()).unwrap();
        selections
            .next()
            .expect("Unexpected open-file dialog")
            .map(|path| vec![path])
    });
    let mut app = EmulatorApp::with_file_picker(&creation, picker);
    app.player.native.library_root = Some(library.path().to_owned());
    app.navigate_player(PlayerScreen::Configuration);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    let before = harness.state().file_history().clone();
    let kickstarts = library.path().join("kickstarts");

    harness
        .get_by_role_and_label(Role::Button, "Add Kickstart")
        .click_accesskit();
    common::settle_harness(&mut harness);
    assert_eq!(calls.len(), 1);
    assert_eq!(harness.state().file_history(), &before);
    assert!(!kickstarts.exists());
    assert!(harness.state().file_error.is_none());

    harness
        .get_by_role_and_label(Role::Button, "Add Kickstart")
        .click_accesskit();
    common::settle_harness(&mut harness);
    assert_eq!(calls.len(), 2);
    assert_eq!(std::fs::read(kickstarts.join("boot.rom")).unwrap(), rom);
    let history = harness.state().file_history();
    assert_eq!(history.roms, [std::path::absolute(&path).unwrap()]);
    assert_eq!(history.rom_picker_directory(), Some(source.path()));
    assert!(harness.state().file_error.is_none());
}

#[test]
fn invalid_rom_displays_a_dismissible_error_and_can_be_retried() {
    let library = tempfile::tempdir().unwrap();
    common::empty_library_game(library.path(), "Retry boot");
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("load.rom");
    std::fs::write(&path, vec![0x55; 524288]).unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(library.path().to_owned());
    app.navigate_player(PlayerScreen::Library);
    app.navigate_player(PlayerScreen::Configuration);
    let before = common::snapshot(&mut app);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    let error = harness.state_mut().import_kickstart(&path).unwrap_err();
    common::settle_harness(&mut harness);
    assert_eq!(common::snapshot(harness.state_mut()), before);
    assert!(error.contains("expected 262144 bytes (256 KiB), got 524288 bytes"));
    assert!(!library.path().join("kickstarts").exists());
    harness.get_by_label("File operation failed");
    assert_eq!(harness.get_all_by_label(&error).count(), 2);
    common::settle_harness(&mut harness);
    assert_eq!(harness.state().file_error.as_ref(), Some(&error));

    harness.get_by_label("Close").click_accesskit();
    common::settle_harness(&mut harness);
    assert!(harness.state().file_error.is_none());
    let rom = boot_rom();
    std::fs::write(&path, &rom).unwrap();
    harness.state_mut().import_kickstart(&path).unwrap();
    common::settle_harness(&mut harness);
    assert_eq!(common::snapshot(harness.state_mut()), before);
    assert_eq!(
        std::fs::read(library.path().join("kickstarts/load.rom")).unwrap(),
        rom
    );
    common::choose_profile_kickstart(&mut harness, "load.rom");
    harness.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut harness);
    let generation = harness.state().host.status.generation;
    common::launch_library_game(&mut harness, "Retry boot");
    assert_eq!(harness.state().host.status.generation, generation + 1);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    assert!(harness.state().file_error.is_none());
    assert_eq!(
        common::snapshot(harness.state_mut())
            .physical_memory
            .kickstart_rom(),
        rom
    );
}

#[test]
fn invalid_local_snapshot_sources_display_a_dismissible_error_without_restoring() {
    let library = tempfile::tempdir().unwrap();
    let game = common::empty_library_game(library.path(), "Retry local progress");
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(library.path().to_path_buf());
    let before = common::snapshot(&mut app);
    let mut source = debugger::DebuggerSession::new();
    let rom = boot_rom();
    save_state::launch::install_rom(
        &mut source.machine,
        &mut source.sources,
        save_state::SourceImage {
            name: None,
            bytes: rom.clone(),
        },
    )
    .unwrap();
    source.machine.cpu.state.set_d_long(7, 0xcafe_beef);
    let mut save = save_state::SaveState::capture(&source.machine, &source.sources).unwrap();
    save.header.association.game_id = Some(game.manifest.id.clone());
    let json = save.to_json().unwrap();
    let path = gui::game_library::persist_save(&game, &json).unwrap();
    let ctx = egui::Context::default();
    let generation = app.host.status.generation;
    for size in [0, 262143, 524288, 262144] {
        app.player.native.restore_kickstart = Some(save_state::SourceImage {
            name: None,
            bytes: vec![0x11; size],
        });
        app.start_library_game(game.clone(), Some(path.clone()), false);
        common::settle(&mut app, &ctx);
        assert_eq!(common::snapshot(&mut app), before);
        assert_eq!(app.host.status.generation, generation);
        let error = app.file_error.take().unwrap();
        assert!(error.contains("Kickstart ROM"), "{error}");
        if size == 262144 {
            assert!(error.contains("content does not match"), "{error}");
        } else {
            assert!(error.contains("262144 bytes"), "{error}");
            assert!(error.contains(&format!("received {size} bytes")), "{error}");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
    }

    app.player.native.restore_kickstart = Some(save_state::SourceImage {
        name: None,
        bytes: rom.clone(),
    });
    let mut broken: serde_json::Value = serde_json::from_str(&json).unwrap();
    broken["state"]["physical_memory"]["kickstart_rom"]["sha256"] = "bad digest".into();
    std::fs::write(&path, broken.to_string()).unwrap();
    app.start_library_game(game.clone(), Some(path.clone()), false);
    common::settle(&mut app, &ctx);
    assert_eq!(common::snapshot(&mut app), before);
    let error = app.file_error.clone().unwrap();
    assert!(error.contains("SHA-256 digest"));
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    harness.get_by_label(&error);
    harness.get_by_label("Close").click_accesskit();
    common::settle_harness(&mut harness);
    assert!(harness.state().file_error.is_none());
    assert_eq!(common::snapshot(harness.state_mut()), before);

    std::fs::write(&path, &json).unwrap();
    let generation = harness.state().host.status.generation;
    harness
        .state_mut()
        .start_library_game(game, Some(path.clone()), false);
    common::wait_harness(&mut harness, |app| app.host.status.running);
    assert!(harness.state().file_error.is_none());
    assert!(harness.state().host.status.generation > generation);
    harness.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut harness, |app| !app.host.status.running);
    let restored = common::snapshot(harness.state_mut());
    assert_eq!(restored.cpu.d_long(7), 0xcafe_beef);
    assert_eq!(restored.physical_memory.kickstart_rom(), rom);
    assert_eq!(std::fs::read_to_string(path).unwrap(), json);
}

#[test]
fn firmware_start_boots_reset_vectors_and_preserves_the_active_rom_on_failed_import() {
    let library = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    common::empty_library_game(library.path(), "Reset vectors");
    let first_path = source.path().join("first.rom");
    let path = source.path().join("boot.rom");
    let invalid_path = source.path().join("invalid.rom");
    std::fs::write(&invalid_path, [0; 1024]).unwrap();
    let rom = boot_rom();
    std::fs::write(&path, &rom).unwrap();
    let mut first_rom = rom.clone();
    first_rom[0x200] = 0x71;
    std::fs::write(&first_path, &first_rom).unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(library.path().to_owned());
    app.navigate_player(PlayerScreen::Library);
    app.navigate_player(PlayerScreen::Configuration);
    app.import_kickstart(&first_path).unwrap();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1024.0, 600.0))
        .build_ui_state(|ui, app: &mut EmulatorApp| app.update_ui(ui), app);
    common::settle_harness(&mut harness);
    common::choose_profile_kickstart(&mut harness, "first.rom");
    harness.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut harness);
    common::launch_library_game(&mut harness, "Reset vectors");
    common::open_configurations(&mut harness);
    assert!(!harness.state().host.status.running);
    assert_eq!(
        common::snapshot(harness.state_mut())
            .physical_memory
            .kickstart_rom(),
        first_rom
    );
    let generation = harness.state().host.status.generation;
    let before = common::snapshot(harness.state_mut());
    harness.state_mut().import_kickstart(&path).unwrap();
    assert_eq!(harness.state().host.status.generation, generation);
    assert_eq!(common::snapshot(harness.state_mut()), before);
    let history = harness.state().file_history().clone();
    assert_eq!(
        history.roms,
        [
            std::path::absolute(&path).unwrap(),
            std::path::absolute(&first_path).unwrap(),
        ]
    );

    common::choose_profile_kickstart(&mut harness, "boot.rom");
    assert_eq!(common::snapshot(harness.state_mut()), before);
    harness.get_by_label("Save").click_accesskit();
    common::settle_harness(&mut harness);
    common::launch_library_game(&mut harness, "Reset vectors");
    common::wait_harness(&mut harness, |app| {
        app.host.status.generation > generation && app.host.status.field_number > 0
    });
    assert!(harness.state().host.status.running);
    assert_eq!(harness.state().host.status.generation, generation + 1);
    assert_eq!(harness.state().file_history(), &history);
    let cck = harness.state().host.status.cck;
    let error = harness
        .state_mut()
        .import_kickstart(&invalid_path)
        .unwrap_err();
    assert!(error.contains("got 1024 bytes"));
    common::wait_harness(&mut harness, |app| app.host.status.cck > cck);
    assert!(harness.state().host.status.running);
    assert_eq!(harness.state().file_history(), &history);
    assert_eq!(harness.state().host.status.generation, generation + 1);

    let app = harness.state_mut();
    let ctx = egui::Context::default();
    common::command(app, HostCommand::Pause);
    common::wait(app, &ctx, |app| !app.host.status.running);
    let before = common::snapshot(app);
    assert_eq!(app.import_kickstart(&invalid_path).unwrap_err(), error);
    assert_eq!(common::snapshot(app), before);
    assert_eq!(app.file_history(), &history);
    assert_eq!(app.host.status.generation, generation + 1);
    let inspection = common::snapshot(app);
    assert_eq!(inspection.cpu.instruction_pc(), 0xfc0008);
    assert_eq!(inspection.cpu.a_long(7), 0x40000);
    assert_eq!(inspection.physical_memory.read_word_debug(0), 0x0004);
    assert_eq!(inspection.physical_memory.kickstart_rom(), rom);
    app.file_error = None;
    common::settle_harness(&mut harness);
    assert!(harness.query_by_label("ROM: boot.rom").is_none());
}

fn boot_rom() -> Vec<u8> {
    let mut rom = vec![0xff; 262144];
    rom[..4].copy_from_slice(&0x0004_0000_u32.to_be_bytes());
    rom[4..8].copy_from_slice(&0x00fc_0008_u32.to_be_bytes());
    rom[8..10].copy_from_slice(&[0x60, 0xfe]); // BRA *
    rom
}

#[test]
fn unavailable_patched_rom_leaves_local_progress_and_quicksave_designation_intact() {
    let library = tempfile::tempdir().unwrap();
    let game = common::empty_library_game(library.path(), "Progress with firmware");
    std::fs::write(library.path().join("boot.rom"), boot_rom()).unwrap();
    let mut app = EmulatorApp::default();
    app.player.native.library_root = Some(library.path().to_path_buf());
    app.player.catalog.configurations[0].launch.rom = "boot.rom".into();
    app.start_library_game(game.clone(), None, true);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(common::show_full_viewport, app);
    common::wait_harness(&mut h, |app| app.host.status.running);
    h.get_by_label("Pause").click_accesskit();
    common::wait_harness(&mut h, |app| !app.host.status.running);
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| app.player.native.saves.len() == 1);
    let existing = h.state().player.native.saves[0].path.clone();
    let bytes = std::fs::read(&existing).unwrap();
    let designation = existing.with_file_name("quicksave.txt");
    let designated = std::fs::read(&designation).unwrap();
    common::edit_fixture(
        h.state_mut(),
        HostCommand::Studio(StudioCommand::WriteMemory {
            address: config::address_map::KICKSTART_BASE + 512,
            bytes: vec![0x25],
            restart_instruction: false,
        }),
    )
    .value
    .unwrap();
    let before = common::snapshot(h.state_mut());
    let generation = h.state().host.status.generation;
    h.get_by_label("Quick save").click_accesskit();
    common::wait_harness(&mut h, |app| app.file_error.is_some());
    let message = h.state().file_error.as_deref().unwrap();
    assert!(
        message.contains("Could not capture quicksave") && message.contains("Kickstart ROM"),
        "{message}"
    );
    assert_eq!(h.state().host.status.generation, generation);
    assert_eq!(common::snapshot(h.state_mut()), before);
    assert_eq!(std::fs::read(&existing).unwrap(), bytes);
    assert_eq!(std::fs::read(&designation).unwrap(), designated);
    let entries = gui::game_library::saves(&game).unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, existing);
    assert!(entries[0].quicksave);
}
